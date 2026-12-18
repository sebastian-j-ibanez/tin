//! Nonsecret profile storage and a stdin-only FreeRDP launcher.
//!
//! Uses `/args-from:stdin` and `/gateway:...,p:...` as documented by the
//! installed xfreerdp3(1) manual. A successful `connect` means the process was
//! started and its options written, not that authentication succeeded.

use crate::{desktop::Desktop, gateway::GatewayOptions};
use std::env;
use std::fs;
#[cfg(test)]
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};

const HEADER: &str = "tin-profile-v1";
#[cfg(test)]
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// Only nonsecret settings are stored here. Passwords are supplied to `connect`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub desktop: Desktop,
    pub server: String,
    /// May include a domain prefix, for example `DOMAIN\user`.
    pub username: String,
    pub gateway: String,
    pub gateway_options: GatewayOptions,
    pub gateway_username: String,
    /// Optional: leave empty when the gateway account does not need a domain.
    pub gateway_domain: String,
    pub load_balance_info: String,
}

impl Profile {
    /// Load `$XDG_CONFIG_HOME/tin/profile.conf`, falling back to
    /// `$HOME/.config/tin/profile.conf`. An absent file returns defaults.
    /// Incomplete profiles may be loaded/saved; call `validate` before connecting.
    pub fn load() -> Result<Self, String> {
        Self::load_from(&profile_path()?)
    }

    /// Check required connection fields and reject option/line injection.
    /// Empty load-balance info disables that option; the domain is optional.
    pub fn validate(&self) -> Result<(), String> {
        self.validate_values()?;
        for (name, value) in [("Server", &self.server), ("Username", &self.username)] {
            if value.trim().is_empty() {
                return Err(format!("{name} is required"));
            }
        }
        self.validate_gateway()
    }

    fn fields(&self) -> [(&str, &str); 6] {
        [
            ("server", &self.server),
            ("username", &self.username),
            ("gateway", &self.gateway),
            ("gateway_username", &self.gateway_username),
            ("gateway_domain", &self.gateway_domain),
            ("load_balance_info", &self.load_balance_info),
        ]
    }

    fn validate_values(&self) -> Result<(), String> {
        self.desktop.validate()?;
        for (_, value) in self.fields() {
            validate_line(value)?;
        }
        // Never persist a composite gateway argument pasted into the host field.
        if self.gateway.contains(',') {
            return Err("Enter only a gateway host and optional port.".into());
        }
        Ok(())
    }

    pub(crate) fn encode(&self) -> Result<String, String> {
        self.validate_values()?;
        let mut text = format!("{HEADER}\n");
        for (name, value) in self.fields() {
            text.push_str(name);
            text.push('=');
            text.push_str(value);
            text.push('\n');
        }
        if self.gateway_options != GatewayOptions::default() {
            text.push_str("gateway_options=");
            text.push_str(
                &serde_json::to_string(&self.gateway_options)
                    .map_err(|_| "Could not encode gateway settings")?,
            );
            text.push('\n');
        }
        // Older readers enable sharing if the desktop section is omitted.
        text.push_str("desktop=");
        text.push_str(
            &serde_json::to_string(&self.desktop)
                .map_err(|_| "Could not encode desktop settings")?,
        );
        text.push('\n');
        Ok(text)
    }

    pub(crate) fn decode(text: &str) -> Result<Self, String> {
        // Split on LF explicitly: `lines()` would silently strip an injected CR.
        let mut lines = text.split_terminator('\n');
        if lines.next() != Some(HEADER) {
            return Err("Unsupported profile format".into());
        }
        let mut profile = Self::default();
        let mut seen = std::collections::HashSet::new();
        for line in lines {
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| "Invalid profile format".to_string())?;
            if !seen.insert(key) {
                return Err("Duplicate profile field".into());
            }
            let target = match key {
                "gateway_options" => {
                    validate_line(value)?;
                    profile.gateway_options =
                        serde_json::from_str(value).map_err(|_| "Invalid gateway settings")?;
                    continue;
                }
                "desktop" => {
                    validate_line(value)?;
                    profile.desktop =
                        serde_json::from_str(value).map_err(|_| "Invalid desktop settings")?;
                    continue;
                }
                "server" => &mut profile.server,
                "username" => &mut profile.username,
                "gateway" => &mut profile.gateway,
                "gateway_username" => &mut profile.gateway_username,
                "gateway_domain" => &mut profile.gateway_domain,
                "load_balance_info" => &mut profile.load_balance_info,
                _ => return Err("Unknown profile field".into()),
            };
            *target = value.into();
        }
        profile.validate_values()?;
        Ok(profile)
    }

    fn load_from(path: &Path) -> Result<Self, String> {
        match fs::read_to_string(path) {
            Ok(text) => Self::decode(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("Could not read profile: {error}")),
        }
    }

    #[cfg(test)]
    fn save_to(&self, path: &Path) -> Result<(), String> {
        let text = self.encode()?;
        let directory = path.parent().ok_or("Invalid profile location")?;
        fs::create_dir_all(directory)
            .map_err(|error| format!("Could not create profile directory: {error}"))?;
        // A sibling temporary file keeps rename atomic on the same filesystem.
        // create_new avoids following an existing temporary file or symlink.
        for _ in 0..32 {
            let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let temporary = directory.join(format!(".profile-{}-{id}.tmp", std::process::id()));
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = match options.open(&temporary) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("Could not create profile file: {error}")),
            };
            let result = (|| {
                file.write_all(text.as_bytes())?;
                file.sync_all()?;
                drop(file);
                fs::rename(&temporary, path)
            })();
            if result.is_err() {
                let _ = fs::remove_file(&temporary);
            }
            return result.map_err(|error| format!("Could not save profile: {error}"));
        }
        Err("Could not allocate a temporary profile file".into())
    }
}

pub(crate) fn profile_path() -> Result<PathBuf, String> {
    let xdg = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let home = env::var_os("HOME").map(PathBuf::from);
    config_path(xdg.as_deref(), home.as_deref())
}

fn config_path(xdg: Option<&Path>, home: Option<&Path>) -> Result<PathBuf, String> {
    // XDG requires absolute paths; ignore empty or relative values.
    let base = if let Some(path) = xdg.filter(|path| path.is_absolute()) {
        path.to_path_buf()
    } else if let Some(path) = home.filter(|path| path.is_absolute()) {
        path.join(".config")
    } else {
        return Err("An absolute XDG_CONFIG_HOME or HOME is required".into());
    };
    Ok(base.join("tin/profile.conf"))
}

pub(crate) fn address_with_port(address: &str, separate_port: &str) -> Result<String, String> {
    let invalid = || "Invalid RDP server or gateway address".to_string();
    if address.is_empty()
        || address.chars().any(|c| c.is_whitespace() || c.is_control())
        || address.contains([',', '/', '\\', '\'', '"'])
    {
        return Err(invalid());
    }
    let (host, embedded_port) = if let Some(rest) = address.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or_else(invalid)?;
        host.parse::<std::net::Ipv6Addr>().map_err(|_| invalid())?;
        let port = if tail.is_empty() {
            None
        } else {
            Some(tail.strip_prefix(':').ok_or_else(invalid)?)
        };
        (format!("[{host}]"), port)
    } else if address.matches(':').count() > 1 {
        address
            .parse::<std::net::Ipv6Addr>()
            .map_err(|_| invalid())?;
        (format!("[{address}]"), None)
    } else if let Some((host, port)) = address.split_once(':') {
        (host.to_owned(), Some(port))
    } else {
        (address.to_owned(), None)
    };
    if host.is_empty() || host.contains(['[', ']']) && !host.starts_with('[') {
        return Err(invalid());
    }
    let parse_port = |p: &str| -> Result<u16, String> {
        if !p.bytes().all(|c| c.is_ascii_digit()) {
            return Err("Invalid RDP server port".into());
        }
        p.parse::<u16>()
            .ok()
            .filter(|p| *p != 0)
            .ok_or_else(|| "Invalid RDP server port".into())
    };
    let embedded = embedded_port.map(parse_port).transpose()?;
    let separate = if separate_port.is_empty() {
        None
    } else {
        Some(parse_port(separate_port)?)
    };
    if embedded.zip(separate).is_some_and(|(a, b)| a != b) {
        return Err("Conflicting RDP server ports".into());
    }
    Ok(match separate.or(embedded) {
        Some(p) => format!("{host}:{p}"),
        None => host,
    })
}

fn validate_line(value: &str) -> Result<(), String> {
    if value.contains(['\n', '\r', '\0']) {
        // Never interpolate the offending value: it may be a password.
        Err("Connection values must not contain newline, carriage return, or NUL".into())
    } else {
        Ok(())
    }
}

fn connection_options(
    profile: &Profile,
    password: &str,
    gateway_password: &str,
) -> Result<Vec<String>, String> {
    profile.validate()?;
    validate_line(password)?;
    validate_line(gateway_password)?;
    let mut options = vec![
        format!("/v:{}", profile.server),
        format!("/u:{}", profile.username),
        format!("/p:{password}"),
    ];
    if !profile.gateway.is_empty() {
        options.push(profile.gateway_option(gateway_password)?);
    }
    if !profile.load_balance_info.is_empty() {
        options.push(format!("/load-balance-info:{}", profile.load_balance_info));
    }
    // stdin carries options only. Never wait for an interactive trust decision.
    options.push("/cert:deny".into());
    profile.desktop.append_options(&mut options);
    Ok(options)
}

// xfreerdp3 reports some timeouts as generic connection errors. Scan both
// output streams without logging diagnostics or waiting for EOF from helpers.
#[derive(Default)]
struct FailureDetector {
    tail: Vec<u8>,
    timed_out: bool,
    idle_timeout: bool,
    certificate_rejected: bool,
    gateway_denied: bool,
    refused: bool,
}

impl FailureDetector {
    fn scan(&mut self, chunk: &[u8]) {
        if self.idle_timeout {
            return;
        }
        self.tail.extend_from_slice(chunk);
        self.tail.make_ascii_lowercase();
        let text = String::from_utf8_lossy(&self.tail);
        // A connection attempt can time out before a later session goes idle.
        self.idle_timeout = text.contains("errinfo_idle_timeout")
            || text.contains("the idle session limit timer on the server has elapsed");
        self.certificate_rejected |= text.contains("certificate not trusted, aborting")
            || text.contains("host key verification failed")
            || text.contains("no certificate stored, automatically denying");
        self.gateway_denied |= text.contains("gateway connection authorization policy")
            || text.contains("http_status_forbidden")
            || text.contains("gateway authentication failed");
        self.refused |= text.contains("connection refused") || text.contains("econnrefused");
        self.timed_out |= text.contains("timed out")
            || text.contains("etimedout")
            || text.contains("errconnect_activation_timeout")
            || text.contains("timeout waiting for activation")
            || text.contains("http_status_gateway_timeout")
            || text.contains("http_status_request_timeout")
            || text.contains("ms] exceeded") && text.contains("timeout [");
        // Allow a diagnostic to straddle two reads.
        self.tail.drain(..self.tail.len().saturating_sub(64));
    }
}

pub struct Diagnostics {
    reader: UnixStream,
    detector: FailureDetector,
}

impl Diagnostics {
    fn open() -> io::Result<(Self, Stdio, Stdio)> {
        let (reader, writer) = UnixStream::pair()?;
        reader.set_nonblocking(true)?;
        let stdout = OwnedFd::from(writer.try_clone()?).into();
        let stderr = OwnedFd::from(writer).into();
        Ok((
            Self {
                reader,
                detector: FailureDetector::default(),
            },
            stdout,
            stderr,
        ))
    }

    pub fn drain(&mut self) {
        let mut buf = [0; 8192];
        // Return to the stop check even if the child writes continuously.
        for _ in 0..128 {
            match self.reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => self.detector.scan(&buf[..n]),
            }
        }
    }

    pub fn outcome(&mut self, status: ExitStatus) -> Result<String, String> {
        self.drain();
        match status.code() {
            Some(0 | 11 | 145) => Ok("Disconnected.".into()),
            Some(2 | 12) => Ok("Signed out of the remote session.".into()),
            _ => Err(failure_message(status, &self.detector)),
        }
    }
}

fn failure_message(status: ExitStatus, detector: &FailureDetector) -> String {
    // XF_EXIT_CODE in FreeRDP's client/X11/xfreerdp.h. A failed attempt
    // can precede a more specific error (e.g. authentication via a gateway).
    match status.code() {
        Some(1) if !detector.idle_timeout => {
            "Session disconnected. It may have timed out due to inactivity. Reconnect to continue."
                .into()
        }
        Some(1 | 3) => "The session timed out due to inactivity. Reconnect to continue.".into(),
        Some(4) => "Sign-in timed out. Please reconnect.".into(),
        Some(131 | 133 | 141 | 142 | 143 | 147) if detector.certificate_rejected => {
            "FreeRDP rejected a certificate. Verify the server and gateway names and ask your administrator to confirm certificate trust.".into()
        }
        Some(131 | 132 | 133 | 134 | 141 | 142 | 143 | 147 | 155) if detector.gateway_denied => {
            "The gateway denied access. Check your gateway credentials and access permissions.".into()
        }
        Some(131 | 133 | 141 | 142 | 143 | 147) if detector.timed_out => {
            "The connection timed out. Check your network and try again.".into()
        }
        Some(131 | 141 | 147) if detector.refused => "Connection refused. Check the host, port and remote desktop service.".into(),
        Some(5) => "Another connection replaced this session.".into(),
        Some(7 | 8 | 9 | 144 | 155 | 158) => "Access denied. Check remote desktop and gateway permissions.".into(),
        Some(10 | 132 | 134 | 154 | 159) => "Sign-in failed. Check the username, domain and passwords for the server and any gateway.".into(),
        Some(128) => "FreeRDP rejected a connection option. Check that xfreerdp3 supports your settings.".into(),
        Some(133 | 130) => "RDP negotiation failed. Check the port and the server’s security requirements.".into(),
        Some(135) => "The account is locked. Contact your administrator before retrying.".into(),
        Some(139 | 140) => "DNS lookup failed. Check the server and gateway names and your VPN connection.".into(),
        Some(131 | 141) => "Could not reach the server or gateway. Check the address, port and network connection.".into(),
        Some(142 | 147) => "The network connection was interrupted. Check your network and gateway, then reconnect.".into(),
        Some(143) => "TLS negotiation failed. Check the server name, certificate trust and TLS configuration.".into(),
        Some(148 | 149 | 152) => "Change your account password before signing in again.".into(),
        Some(150) => "Could not reach the domain controller. Check your network and VPN.".into(),
        Some(151 | 153 | 156 | 157) => "Account access is restricted. Contact your administrator.".into(),
        Some(160) => "The remote computer is starting. Try again shortly.".into(),
        Some(161) => "The server requires Network Level Authentication (NLA). Check your credentials and server policy.".into(),
        None => format!("FreeRDP stopped unexpectedly ({status})."),
        _ => format!("FreeRDP exited ({status})."),
    }
}

/// Spawn without a shell, passing all settings (including passwords) through a
/// pipe, never argv or a file. The caller drains diagnostics and reaps the child.
/// FreeRDP rejects untrusted certificates without an interactive prompt.
/// Secrets remain in process memory and are not securely zeroized.
pub fn connect(
    profile: Profile,
    password: String,
    gateway_password: String,
) -> Result<(Child, Diagnostics), String> {
    let options = connection_options(&profile, &password, &gateway_password)?;
    launch(Command::new("xfreerdp3"), options)
}

fn launch(mut command: Command, options: Vec<String>) -> Result<(Child, Diagnostics), String> {
    let (diagnostics, stdout, stderr) = Diagnostics::open()
        .map_err(|error| format!("Could not open FreeRDP diagnostics: {error}"))?;
    let mut child = command
        .arg("/args-from:stdin")
        .stdin(Stdio::piped())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => {
                "Could not find xfreerdp3. Install the FreeRDP 3 X11 client and check your PATH."
                    .into()
            }
            _ => format!("Could not start FreeRDP: {error}"),
        })?;
    let result = (|| -> io::Result<()> {
        let mut stdin = child.stdin.take().ok_or_else(|| {
            io::Error::new(io::ErrorKind::BrokenPipe, "FreeRDP input is unavailable")
        })?;
        for option in &options {
            stdin.write_all(option.as_bytes())?;
            stdin.write_all(b"\n")?;
        }
        // Drop closes the pipe on success and on every error path.
        Ok(())
    })();
    if let Err(error) = result {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("Could not send FreeRDP options: {error}"));
    }
    Ok((child, diagnostics))
}

// xfreerdp3 opens an X11 window (also under XWayland). Process creation
// alone can precede that window by several seconds. This is a UI hint only.
pub async fn wait_for_window(
    pid: u32,
    done: &std::sync::atomic::AtomicBool,
    executor: &gpui::BackgroundExecutor,
) -> bool {
    use std::{sync::atomic::Ordering, time::Duration};
    use x11rb::{
        connection::Connection,
        protocol::xproto::{AtomEnum, ConnectionExt},
    };

    // Give the process a moment to start even on desktops without EWMH.
    executor.timer(Duration::from_millis(400)).await;
    if done.load(Ordering::Acquire) {
        return false;
    }
    let Ok((conn, screen)) = x11rb::connect(None) else {
        return false;
    };
    let root = conn.setup().roots[screen].root;
    let atom = |name: &[u8]| {
        conn.intern_atom(true, name)
            .ok()?
            .reply()
            .ok()
            .map(|r| r.atom)
    };
    let (Some(clients), Some(owner)) = (atom(b"_NET_CLIENT_LIST"), atom(b"_NET_WM_PID")) else {
        return false;
    };
    if clients == 0 || owner == 0 {
        return false;
    }

    // Continue observing late windows at a lower rate. Forget IDs once
    // windows disappear so a recycled ID cannot hide the desktop.
    let mut other_windows = std::collections::HashSet::new();
    let start = std::time::Instant::now();
    loop {
        if done.load(Ordering::Acquire) {
            return false;
        }
        let Some(list) = conn
            .get_property(false, root, clients, AtomEnum::WINDOW, 0, u32::MAX)
            .ok()
            .and_then(|request| request.reply().ok())
        else {
            return false;
        };
        let Some(windows) = list.value32() else {
            return false;
        };
        let windows: std::collections::HashSet<_> = windows.collect();
        other_windows.retain(|id| windows.contains(id));
        for window in windows {
            if other_windows.contains(&window) {
                continue;
            }
            let property = conn
                .get_property(false, window, owner, AtomEnum::CARDINAL, 0, 1)
                .ok()
                .and_then(|request| request.reply().ok());
            if let Some(id) = property.and_then(|p| p.value32()?.next()) {
                if id == pid {
                    return true;
                }
                other_windows.insert(window);
            }
        }
        let delay = if start.elapsed() < Duration::from_secs(20) {
            200
        } else {
            2000
        };
        executor.timer(Duration::from_millis(delay)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::os::unix::process::ExitStatusExt;

    fn exit(code: i32) -> ExitStatus {
        ExitStatus::from_raw(code << 8)
    }

    #[test]
    fn certificate_rejection_requires_explicit_evidence() {
        let mut detector = FailureDetector::default();
        detector.scan(b"private name: ERRCONNECT_TLS_CONNECT_FAILED");
        assert!(!detector.certificate_rejected);
        detector.scan(b"certificate not tru");
        detector.scan(b"sted, aborting.");
        let message = failure_message(exit(143), &detector);
        assert!(message.contains("rejected a certificate"));
        assert!(!message.contains("private name"));
    }

    #[test]
    fn timeout_exit_codes_are_distinct() {
        let mut detector = FailureDetector::default();
        assert!(failure_message(exit(3), &detector).contains("inactivity"));
        assert!(failure_message(exit(4), &detector).contains("Sign-in timed out"));
        assert!(failure_message(exit(141), &detector).contains("reach"));
        detector.scan(b"Connection timed out");
        assert!(failure_message(exit(132), &detector).contains("Sign-in failed"));
    }

    #[test]
    fn disconnect_only_confirms_inactivity_with_idle_evidence() {
        let mut detector = FailureDetector::default();
        let message = failure_message(exit(1), &detector);
        assert!(message.contains("may have timed out due to inactivity"));
        assert!(!message.contains("credentials"));
        detector.scan(b"Connection timed out");
        assert_eq!(failure_message(exit(1), &detector), message);
        detector.scan(b"private data: ERRINFO_IDLE_");
        detector.scan(b"TIMEOUT [0x00000003]");
        let confirmed = failure_message(exit(3), &FailureDetector::default());
        assert_eq!(failure_message(exit(1), &detector), confirmed);

        let mut detector = FailureDetector::default();
        detector.scan(b"The idle session limit timer on the server has elapsed.");
        assert_eq!(failure_message(exit(1), &detector), confirmed);
    }

    #[test]
    fn detects_split_timeout_without_exposing_output() {
        let mut detector = FailureDetector::default();
        detector.scan(b"timeout: 9000 ms, TCP_USER_TIMEOUT, connection refused");
        assert!(!detector.timed_out);
        detector.scan(b"secret host: Connection TIM");
        detector.scan(b"ED OUT [110]");
        assert!(detector.timed_out);
        for message in [
            "ERRCONNECT_ACTIVATION_TIMEOUT",
            "timeout [9000ms] exceeded",
            "HTTP_STATUS_GATEWAY_TIMEOUT",
        ] {
            let mut detector = FailureDetector::default();
            detector.scan(message.as_bytes());
            assert!(detector.timed_out);
        }
    }

    #[test]
    fn common_exits_preserve_specific_causes_and_unknown_statuses() {
        let (mut diagnostics, _, _) = Diagnostics::open().unwrap();
        for (code, hint) in [
            (132, "Sign-in"),
            (135, "locked"),
            (139, "DNS"),
            (140, "DNS"),
            (143, "TLS"),
            (147, "interrupted"),
            (161, "NLA"),
            (222, "222"),
        ] {
            assert!(diagnostics.outcome(exit(code)).unwrap_err().contains(hint));
        }
        for code in [0, 2, 11, 12, 145] {
            assert!(diagnostics.outcome(exit(code)).is_ok());
        }
        assert!(
            diagnostics
                .outcome(ExitStatus::from_raw(9))
                .unwrap_err()
                .contains("signal")
        );
        diagnostics.detector.scan(b"ECONNREFUSED");
        assert!(
            diagnostics
                .outcome(exit(141))
                .unwrap_err()
                .contains("refused")
        );
        assert!(
            launch(Command::new("/nonexistent/tin-test/xfreerdp3"), vec![])
                .err()
                .unwrap()
                .contains("Install")
        );
    }

    #[test]
    fn launcher_keeps_secrets_off_argv_and_drains_noisy_output() {
        let mut fake = Command::new("sh");
        fake.args([
            "-c",
            r#"
            test "$#" = 1 && test "$1" = /args-from:stdin || exit 201
            grep -qx '/p:synthetic-secret' || exit 202
            head -c 524288 /dev/zero
            printf '\377synthetic-secret gateway authentication failed' >&2
            exit 132
        "#,
            "fake",
        ]);
        let options = connection_options(&profile(), "synthetic-secret", "dummy").unwrap();
        let (mut child, mut diagnostics) = launch(fake, options).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let status = loop {
            diagnostics.drain();
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if std::time::Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("fake client stalled");
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let message = diagnostics.outcome(status).unwrap_err();
        assert!(message.contains("gateway denied"));
        assert!(!message.contains("synthetic-secret"));
    }

    #[test]
    fn drains_both_streams_and_checks_final_output() {
        for stream in ["1", "2"] {
            let (mut diagnostics, stdout, stderr) = Diagnostics::open().unwrap();
            let status = Command::new("sh")
                .args([
                    "-c",
                    &format!("echo 'private data: Connection timed out' >&{stream}; exit 141"),
                ])
                .stdout(stdout)
                .stderr(stderr)
                .status()
                .unwrap();
            let message = diagnostics.outcome(status).unwrap_err();
            assert!(message.contains("connection timed out"));
            assert!(!message.contains("private data"));
        }
    }

    fn profile() -> Profile {
        Profile {
            server: "server:3389".into(),
            username: r"DOMAIN\user".into(),
            gateway: "gateway:443".into(),
            gateway_username: "user".into(),
            gateway_domain: "domain".into(),
            ..Profile::default()
        }
    }

    #[test]
    fn desktop_preferences_round_trip_and_control_session_options() {
        use crate::desktop::{Audio, DesktopSize};
        let mut p = profile();
        let legacy = p.encode().unwrap();
        assert!(legacy.contains(r#""clipboard":false"#));
        assert_eq!(
            Profile::decode(&legacy).unwrap().desktop,
            Desktop::default()
        );
        p.desktop = Desktop {
            dynamic: false,
            size: DesktopSize::Pixels(1920, 1080),
            scale: Some(125),
            audio: Audio::Remote,
            ..Desktop::default()
        };
        let restored = Profile::decode(&p.encode().unwrap()).unwrap();
        assert_eq!(restored, p);
        let options = connection_options(&restored, "", "").unwrap();
        assert!(
            options.ends_with(
                &[
                    "-clipboard",
                    "-dynamic-resolution",
                    "/size:1920x1080",
                    "/scale-desktop:125",
                    "/audio-mode:1"
                ]
                .map(String::from)
            )
        );
        p.desktop.size = DesktopSize::Percent(75);
        p.desktop.audio = Audio::Off;
        let options = connection_options(&p, "", "").unwrap();
        assert!(options.contains(&"/size:75%".into()));
        assert!(options.contains(&"/audio-mode:2".into()));
        p.desktop.scale = Some(99);
        assert!(p.encode().is_err());
        p.desktop.scale = None;
        p.desktop.size = DesktopSize::Pixels(0, 1080);
        assert!(connection_options(&p, "", "").is_err());
    }

    #[test]
    fn defaults_and_required_fields() {
        let defaults = Profile::default();
        assert!(defaults.load_balance_info.is_empty());
        assert!(defaults.validate().is_err());
        assert!(profile().validate().is_ok());
        for index in [0, 1, 3] {
            let mut p = profile();
            match index {
                0 => p.server = " ".into(),
                1 => p.username.clear(),
                2 => p.gateway.clear(),
                _ => p.gateway_username.clear(),
            }
            assert!(p.validate().is_err());
        }
        let mut p = profile();
        p.gateway_domain.clear();
        p.load_balance_info.clear();
        assert!(p.validate().is_ok());
        assert!(
            !connection_options(&p, "", "")
                .unwrap()
                .iter()
                .any(|option| option.starts_with("/load-balance-info:"))
        );
    }

    #[test]
    fn direct_connection_omits_gateway_and_allows_remote_password_commas() {
        let p = Profile {
            server: "host:3389".into(),
            username: "user".into(),
            load_balance_info: String::new(),
            ..Default::default()
        };
        assert!(p.validate().is_ok());
        let options = connection_options(&p, "remote,password", "").unwrap();
        assert!(!options.iter().any(|arg| arg.starts_with("/gateway:")));
        assert!(options.contains(&"/p:remote,password".into()));
        assert!(options.contains(&"/cert:deny".into()));
    }

    #[test]
    fn rejects_injection_in_every_field_and_secret() {
        for invalid in ["\n", "\r", "\0"] {
            for index in 0..6 {
                let mut p = profile();
                let fields = [
                    &mut p.server,
                    &mut p.username,
                    &mut p.gateway,
                    &mut p.gateway_username,
                    &mut p.gateway_domain,
                    &mut p.load_balance_info,
                ];
                fields.into_iter().nth(index).unwrap().push_str(invalid);
                assert!(p.validate().is_err());
                assert!(p.encode().is_err());
            }
            for (password, gateway_password) in [(invalid, "ok"), ("ok", invalid)] {
                let error = connection_options(&profile(), password, gateway_password).unwrap_err();
                assert!(!error.contains(invalid));
            }
        }
        let mut p = profile();
        p.gateway.push_str(",p:injected");
        assert!(p.validate().is_err());
        assert!(p.encode().is_err());
    }

    #[test]
    fn options_match_alias_and_use_documented_gateway_password() {
        let mut p = profile();
        p.load_balance_info = "tsv://MS Terminal Services Plugin.1.Standard".into();
        let options = connection_options(&p, "secret,one", "secret:two with spaces").unwrap();
        assert_eq!(
            options,
            vec![
                "/v:server:3389",
                r"/u:DOMAIN\user",
                "/p:secret,one",
                "/gateway:g:gateway:443,u:user,d:domain,type:rpc,usage-method:direct,p:secret:two with spaces",
                "/load-balance-info:tsv://MS Terminal Services Plugin.1.Standard",
                "/cert:deny",
                "-clipboard",
                "+dynamic-resolution",
                "/size:100%",
                "/audio-mode:0",
            ]
        );
        assert_eq!(
            options.iter().filter(|o| o.starts_with("/cert:")).count(),
            1
        );
    }

    #[test]
    fn gateway_preferences_preserve_legacy_profiles_and_round_trip() {
        use crate::gateway::{Route, Transport};
        let legacy = "tin-profile-v1\nserver=host\nusername=test\ngateway=gw\ngateway_username=user\ngateway_domain=\nload_balance_info=route\n";
        let mut p = Profile::decode(legacy).unwrap();
        assert_eq!(Profile::decode(&p.encode().unwrap()).unwrap(), p);
        assert_eq!(p.gateway_options, GatewayOptions::default());
        for (transport, name) in [
            (Transport::Rpc, "rpc"),
            (Transport::Auto, "auto"),
            (Transport::Http, "http"),
        ] {
            for (route, usage) in [(Route::Always, "direct"), (Route::DirectFirst, "detect")] {
                p.gateway_options = GatewayOptions { transport, route };
                let restored = Profile::decode(&p.encode().unwrap()).unwrap();
                assert_eq!(restored, p);
                let options = connection_options(&restored, "remote", "gateway").unwrap();
                assert_eq!(
                    options[3],
                    format!("/gateway:g:gw,u:user,type:{name},usage-method:{usage},p:gateway")
                );
                assert_eq!(options[4], "/load-balance-info:route");
            }
        }
        for invalid in [
            "{}",
            r#"{"transport":"other","route":"always"}"#,
            r#"{"transport":"rpc","route":"always","password":"secret"}"#,
        ] {
            assert!(Profile::decode(&format!("{legacy}gateway_options={invalid}\n")).is_err());
        }
    }

    #[test]
    fn gateway_escapes_each_field_once_and_keeps_remote_password_literal() {
        let mut p = profile();
        p.gateway_username = r"d,om\O'Neil,one".into();
        p.gateway_domain = "d,om".into();
        let shared = r#"a,b\c"'d\"#;
        let options = connection_options(&p, shared, shared).unwrap();
        assert_eq!(options[2], format!("/p:{shared}"));
        assert_eq!(
            options[3],
            r#"/gateway:g:gateway:443,u:O\'Neil\,one,d:d\,om,type:rpc,usage-method:direct,p:a\,b\\c\"\'d\\"#
        );
        assert!(!p.encode().unwrap().contains(shared));
    }

    #[test]
    fn invalid_or_unresolved_gateway_cannot_be_launched() {
        use crate::gateway::Route;
        for host in [
            " ",
            "host:0",
            "host:70000",
            "host\\",
            "host'",
            "host\"",
            "host,g:other",
        ] {
            let mut p = profile();
            p.gateway = host.into();
            assert!(connection_options(&p, "remote", "gateway").is_err());
        }
        for quote in ['\'', '"'] {
            let mut p = profile();
            p.gateway_domain.push(quote);
            assert!(p.validate().is_err());
            p.gateway_domain.clear();
            p.gateway_username.push(quote);
            assert!(p.validate().is_err());
        }
        let mut p = profile();
        p.gateway_options.route = Route::Review;
        assert!(connection_options(&p, "remote", "gateway").is_err());
        p.gateway.clear();
        assert!(p.validate().is_err());
        p.gateway_options.route = Route::DirectFirst;
        assert!(p.validate().is_err());
    }

    #[test]
    #[ignore = "requires the FreeRDP 3 development package, pkg-config and cc"]
    fn freerdp_gateway_parser() {
        use crate::gateway::{Route, Transport};
        let flags = Command::new("pkg-config")
            .args(["--cflags", "--libs", "freerdp-client3"])
            .output()
            .unwrap();
        assert!(
            flags.status.success(),
            "FreeRDP 3 development files are required"
        );
        let dir = env::current_exe().unwrap().with_extension("gateway-test");
        fs::create_dir_all(&dir).unwrap();
        let probe = dir.join("probe");
        assert!(
            Command::new("cc")
                .args([
                    "-Wno-deprecated-declarations",
                    "tests/gateway_parser.c",
                    "-o"
                ])
                .arg(&probe)
                .args(
                    std::str::from_utf8(&flags.stdout)
                        .unwrap()
                        .split_whitespace()
                )
                .status()
                .unwrap()
                .success()
        );
        let decode = |p: &Profile, remote: &str, password: &str| {
            let options = connection_options(p, remote, password).unwrap();
            let mut child = Command::new(&probe)
                .arg("/args-from:stdin")
                .env("HOME", &dir)
                .env("XDG_CONFIG_HOME", &dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            writeln!(child.stdin.take().unwrap(), "{}", options.join("\n")).unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(
                output.status.success(),
                "FreeRDP did not apply the gateway and certificate policy"
            );
            let decoded = String::from_utf8(output.stdout).unwrap();
            let (mask, gateway) = decoded.split_once('\n').unwrap();
            (mask.to_owned(), gateway.to_owned())
        };
        // Ask the installed parser for the effective bits, including file access.
        use crate::desktop::Direction::*;
        for (data, files, mask) in [
            (Off, Off, "off"),
            (ToRemote, Off, "1"),
            (ToLocal, Off, "16"),
            (Both, Off, "17"),
            (ToRemote, ToRemote, "3"),
            (ToLocal, ToLocal, "48"),
            (Both, ToLocal, "49"),
            (Both, ToRemote, "19"),
            (Both, Both, "51"),
        ] {
            let mut p = profile();
            p.desktop.clipboard = data;
            p.desktop.clipboard_files = files;
            assert_eq!(decode(&p, "dummy", "dummy").0, mask);
        }
        let mut ipv6 = profile();
        ipv6.gateway_domain.clear();
        for (input, host, port) in [
            ("[2001:db8::abcd]", "2001:db8::abcd", 443),
            ("2001:db8::1234", "2001:db8::1234", 443),
            ("[::1]:8443", "::1", 8443),
        ] {
            ipv6.gateway = input.into();
            assert_eq!(
                decode(&ipv6, "dummy", "test").1,
                format!("{host}\n{port}\nuser\n\n0 1 0\ndummy\ntest")
            );
        }
        let mut p = profile();
        p.gateway = "gw.invalid:444".into();
        for (transport, flags) in [
            (Transport::Rpc, "1 0"),
            (Transport::Http, "0 1"),
            (Transport::Auto, "1 1"),
        ] {
            for (route, bypass) in [(Route::Always, 0), (Route::DirectFirst, 1)] {
                p.gateway_options = GatewayOptions { transport, route };
                // An embedded domain must survive an empty domain input.
                (p.gateway_username, p.gateway_domain) = match route {
                    Route::Always => (r"d,om\O'Neil,one".into(), String::new()),
                    _ => ("O'Neil,one".into(), "d,om".into()),
                };
                for password in [
                    "ordinary",
                    " a ☃,b ",
                    "a'b",
                    "a\"b",
                    "a\\b",
                    "end\\",
                    "end'",
                    "end\"",
                    r#"\,\'"\\,"#,
                ] {
                    // Exercise both the shared and independent password paths.
                    let remote = if bypass == 0 { password } else { "dummy" };
                    assert_eq!(
                        decode(&p, remote, password).1,
                        format!(
                            "gw.invalid\n444\nO'Neil,one\nd,om\n{bypass} {flags}\n{remote}\n{password}"
                        )
                    );
                }
            }
        }
    }

    #[test]
    fn format_round_trip_and_malformed_data() {
        let mut p = profile();
        p.username = "  DOMAIN\\user=name ☃  ".into();
        assert_eq!(Profile::decode(&p.encode().unwrap()).unwrap(), p);
        assert_eq!(
            Profile::decode(&Profile::default().encode().unwrap()).unwrap(),
            Profile::default()
        );
        for text in [
            "",
            "tin-profile-v2\n",
            "tin-profile-v1\nbroken\n",
            "tin-profile-v1\npassword=secret\n",
            "tin-profile-v1\nserver=a\nserver=b\n",
            "tin-profile-v1\nserver=a\r\n",
            "tin-profile-v1\nserver=a\0\n",
        ] {
            assert!(Profile::decode(text).is_err());
        }
    }

    #[test]
    fn config_locations() {
        assert_eq!(
            config_path(Some(Path::new("/xdg")), Some(Path::new("/home/u"))).unwrap(),
            Path::new("/xdg/tin/profile.conf")
        );
        for xdg in [None, Some(Path::new("")), Some(Path::new("relative"))] {
            assert_eq!(
                config_path(xdg, Some(Path::new("/home/u"))).unwrap(),
                Path::new("/home/u/.config/tin/profile.conf")
            );
        }
        assert!(config_path(None, None).is_err());
        assert!(config_path(None, Some(Path::new("relative"))).is_err());
    }

    #[test]
    fn persistence_missing_replace_and_invalid_file() {
        let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let directory =
            env::temp_dir().join(format!("tin-profile-test-{}-{id}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(directory.clone());
        let path = directory.join("nested/profile.conf");
        assert_eq!(Profile::load_from(&path).unwrap(), Profile::default());
        profile().save_to(&path).unwrap();
        assert_eq!(Profile::load_from(&path).unwrap(), profile());
        Profile::default().save_to(&path).unwrap();
        assert_eq!(Profile::load_from(&path).unwrap(), Profile::default());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        fs::write(&path, "invalid").unwrap();
        assert!(Profile::load_from(&path).is_err());
        fs::write(&path, [0xff]).unwrap();
        assert!(Profile::load_from(&path).is_err());
    }
}
