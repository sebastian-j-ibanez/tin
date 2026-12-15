//! Import the supported, nonsecret subset of RDP files. Raw files are never
//! forwarded to FreeRDP; unknown properties are reported without their values.
use crate::{
    connection::Profile,
    desktop::{Audio, Desktop, DesktopSize},
};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;

const MAX_BYTES: usize = 1024 * 1024;

#[derive(Debug)]
pub struct ImportResult {
    pub profile: Profile,
    pub warnings: Vec<String>,
}

pub fn load(path: &Path) -> Result<ImportResult, String> {
    let file = std::fs::File::open(path).map_err(|_| "Could not open RDP file".to_string())?;
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read RDP file".to_string())?;
    parse(&bytes)
}

pub fn parse(bytes: &[u8]) -> Result<ImportResult, String> {
    if bytes.len() > MAX_BYTES {
        return Err("RDP files must be no larger than 1 MiB".into());
    }
    let text = decode(bytes)?;
    let mut fields = BTreeMap::<String, String>::new();
    let mut warnings = BTreeSet::new();
    for (line_index, line) in text.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.trim().is_empty() {
            continue;
        }
        let invalid = || format!("Invalid RDP property on line {}", line_index + 1);
        if line.chars().any(char::is_control) {
            return Err(invalid());
        }
        let mut parts = line.splitn(3, ':');
        let name = parts.next().unwrap().trim().to_ascii_lowercase();
        let kind = parts.next().ok_or_else(invalid)?;
        let value = parts.next().ok_or_else(invalid)?;
        if name.is_empty()
            || name.len() > 128
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b" _.-".contains(&c))
            || !matches!(kind, "s" | "i" | "b")
        {
            return Err(invalid());
        }
        let expected = match name.as_str() {
            "full address" | "username" | "domain" | "gatewayhostname" | "gatewayusername"
            | "gatewaydomain" | "loadbalanceinfo" => Some("s"),
            "server port" | "gatewayusagemethod" | "audiomode" | "redirectclipboard"
            | "dynamic resolution" | "desktopwidth" | "desktopheight" | "desktopscalefactor" => {
                Some("i")
            }
            _ => None,
        };
        if let Some(expected) = expected {
            if kind != expected {
                return Err(format!("Incorrect RDP type for {name}"));
            }
            if expected == "i"
                && (value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()))
            {
                return Err(format!("Invalid integer RDP property: {name}"));
            }
            if fields.insert(name.clone(), value.to_owned()).is_some() {
                return Err(format!("Duplicate RDP property: {name}"));
            }
        } else if name.contains("password") || matches!(name.as_str(), "signature" | "signscope") {
            warnings.insert("Embedded passwords and signatures are not imported".to_string());
        } else {
            warnings.insert(format!("Unsupported RDP setting: {name} ({kind})"));
        }
    }
    let mut take = |key: &str| fields.remove(key).unwrap_or_default();
    let address = take("full address");
    let port = take("server port");
    let username = take("username");
    let domain = take("domain");
    let mut gateway = take("gatewayhostname");
    let gateway_username = take("gatewayusername");
    let gateway_domain = take("gatewaydomain");
    let load_balance_info = take("loadbalanceinfo");
    let usage = take("gatewayusagemethod");
    let server = address_with_port(&address, &port)?;
    if !gateway.is_empty() {
        address_with_port(&gateway, "")?;
    }
    let username = combine_domain(&username, &domain)?;
    if [&gateway, &gateway_username, &gateway_domain]
        .iter()
        .any(|v| v.contains(','))
    {
        return Err("Gateway settings must not contain commas".into());
    }
    if !usage.is_empty() {
        match usage.parse::<u32>() {
            Ok(0 | 4) => {
                gateway.clear();
            }
            Ok(1) if gateway.is_empty() => {
                return Err("RDP file requires a gateway but has no gateway hostname".into());
            }
            Ok(1) => (),
            Ok(2 | 3) => {
                warnings.insert(if gateway.is_empty() {
                "Gateway fallback/default behavior is unsupported; this profile uses a direct connection".into()
            } else {
                "Gateway fallback/default behavior is unsupported; this profile always uses the imported gateway".into()
            });
            }
            _ => return Err("Invalid gatewayusagemethod".into()),
        }
    }
    if username.trim().is_empty() {
        warnings.insert(
            "Remote username was not included in the RDP file. Enter it in Credentials.".into(),
        );
    }
    if !gateway.is_empty() && gateway_username.trim().is_empty() {
        warnings.insert("Gateway username was not included in the RDP file. Enter it in Credentials; add a gateway domain if your account requires one.".into());
    }
    Ok(ImportResult {
        profile: Profile {
            desktop: import_desktop(&fields, &mut warnings)?,
            server,
            username,
            gateway,
            gateway_username,
            gateway_domain,
            load_balance_info,
        },
        warnings: warnings.into_iter().collect(),
    })
}

fn import_desktop(
    fields: &BTreeMap<String, String>,
    warnings: &mut BTreeSet<String>,
) -> Result<Desktop, String> {
    let mut desktop = Desktop::default();
    let integer = |name: &str| {
        fields
            .get(name)
            .map(|s| {
                s.parse::<u16>()
                    .map_err(|_| format!("Invalid RDP value for {name}"))
            })
            .transpose()
    };
    for (name, flag) in [
        ("redirectclipboard", &mut desktop.clipboard),
        ("dynamic resolution", &mut desktop.dynamic),
    ] {
        match integer(name)? {
            Some(0) => *flag = false,
            Some(1) => *flag = true,
            Some(_) => return Err(format!("Invalid RDP value for {name}")),
            None => (),
        }
    }
    if let Some(mode) = integer("audiomode")? {
        desktop.audio = match mode {
            0 => Audio::Local,
            1 => Audio::Remote,
            2 => Audio::Off,
            _ => return Err("Invalid RDP audio mode".into()),
        };
    }
    match (integer("desktopwidth")?, integer("desktopheight")?) {
        (None, None) => (),
        (Some(w), Some(h)) if DesktopSize::Pixels(w, h).valid() => {
            desktop.size = DesktopSize::Pixels(w, h)
        }
        _ => {
            warnings.insert("Missing or unsupported desktop dimensions. Using 100%.".into());
        }
    }
    if let Some(scale) = integer("desktopscalefactor")? {
        if (100..=500).contains(&scale) {
            desktop.scale = Some(scale);
        } else {
            warnings.insert("Unsupported desktop scaling. Using the FreeRDP default.".into());
        }
    }
    Ok(desktop)
}

fn decode(bytes: &[u8]) -> Result<String, String> {
    let error = || "RDP file must contain valid UTF-8 or BOM-marked UTF-16".to_string();
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        if !bytes.len().is_multiple_of(2) {
            return Err(error());
        }
        let little = bytes[0] == 0xff;
        let words: Vec<_> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| {
                if little {
                    u16::from_le_bytes([p[0], p[1]])
                } else {
                    u16::from_be_bytes([p[0], p[1]])
                }
            })
            .collect();
        String::from_utf16(&words).map_err(|_| error())
    } else {
        String::from_utf8(
            bytes
                .strip_prefix(&[0xef, 0xbb, 0xbf])
                .unwrap_or(bytes)
                .to_vec(),
        )
        .map_err(|_| error())
    }
}

fn combine_domain(username: &str, domain: &str) -> Result<String, String> {
    if domain.is_empty() || username.is_empty() {
        return Ok(username.to_owned());
    }
    if let Some((existing, _)) = username.split_once('\\') {
        if !existing.eq_ignore_ascii_case(domain) {
            return Err("Conflicting RDP username and domain".into());
        }
        return Ok(username.to_owned());
    }
    if username.contains('@') {
        return Err("RDP file specifies both a UPN username and a separate domain; review credentials manually".into());
    }
    if domain.contains(['\\', '@']) {
        return Err("Invalid RDP domain".into());
    }
    Ok(format!("{domain}\\{username}"))
}

fn address_with_port(address: &str, separate_port: &str) -> Result<String, String> {
    let invalid = || "Invalid RDP server or gateway address".to_string();
    if address.is_empty()
        || address.chars().any(|c| c.is_whitespace() || c.is_control())
        || address.contains([',', '/', '\\'])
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_desktop_preferences_and_reports_incomplete_sizes() {
        let result = parse(b"full address:s:host\nusername:s:user\ndesktopwidth:i:1366\ndesktopheight:i:768\ndesktopscalefactor:i:120\ndynamic resolution:i:0\nredirectclipboard:i:0\naudiomode:i:2").unwrap();
        assert!(result.warnings.is_empty());
        assert_eq!(
            result.profile.desktop,
            Desktop {
                size: DesktopSize::Pixels(1366, 768),
                scale: Some(120),
                dynamic: false,
                clipboard: false,
                audio: Audio::Off,
                ..Desktop::default()
            }
        );
        let partial = parse(
            b"full address:s:host\nusername:s:user\ndesktopheight:i:900\ndesktopscalefactor:i:0",
        )
        .unwrap();
        assert_eq!(partial.profile.desktop, Desktop::default());
        assert_eq!(partial.warnings.len(), 2);
        assert!(parse(b"full address:s:host\nredirectclipboard:i:3").is_err());
    }

    #[test]
    fn maps_nonsecret_fields() {
        let imported = parse(b"full address:s:host\r\nserver port:i:3390\r\nusername:s:user\r\ndomain:s:ORG\r\ngatewayhostname:s:gateway\r\ngatewayusername:s:gwuser\r\ngatewaydomain:s:GW\r\nloadbalanceinfo:s:tsv://route:one\r\ngatewayusagemethod:i:1\r\n").unwrap();
        assert_eq!(imported.profile.server, "host:3390");
        assert_eq!(imported.profile.username, "ORG\\user");
        assert_eq!(imported.profile.gateway_username, "gwuser");
        assert_eq!(imported.profile.gateway_domain, "GW");
        assert_eq!(imported.profile.load_balance_info, "tsv://route:one");
        assert!(imported.warnings.is_empty());
    }
    #[test]
    fn handles_encodings() {
        let text = "full address:s:host\r\nusername:s:héllo";
        for little in [true, false] {
            let mut bytes = if little {
                vec![0xff, 0xfe]
            } else {
                vec![0xfe, 0xff]
            };
            for word in text.encode_utf16() {
                bytes.extend(if little {
                    word.to_le_bytes()
                } else {
                    word.to_be_bytes()
                });
            }
            assert_eq!(parse(&bytes).unwrap().profile.username, "héllo");
        }
        let mut bom = vec![0xef, 0xbb, 0xbf];
        bom.extend(text.as_bytes());
        assert!(parse(&bom).is_ok());
        for invalid in [
            &[0xff][..],
            &[0xff, 0xfe, 0][..],
            &[0xfe, 0xff, 0xd8, 0][..],
        ] {
            assert!(parse(invalid).is_err());
        }
    }
    #[test]
    fn rejects_ambiguous_or_unsafe_inputs_without_echoing_values() {
        for field in ["server port", "gatewayusagemethod"] {
            for value in ["", " ", "+1", "-1", "1 "] {
                let input = format!("full address:s:host\n{field}:i:{value}");
                assert!(parse(input.as_bytes()).is_err());
            }
        }
        for suffix in [
            "full address:s:other",
            "server port:i:0",
            "server port:i:65536",
            "username:i:123",
            "gatewayhostname:s:host,p:secret",
            "username:s:secret\0value",
            "username:s:secret\rvalue",
            "gatewayusagemethod:i:9",
        ] {
            let input = format!("full address:s:host\n{suffix}");
            let error = parse(input.as_bytes()).unwrap_err();
            assert!(!error.contains("secret"));
        }
        assert!(parse(b"full address:s:host:3389\nserver port:i:3390").is_err());
        assert!(parse(b"full address:s:host\nusername:s:A\\user\ndomain:s:B").is_err());
        assert!(parse(b"full address:s:host\ngatewayusagemethod:i:1").is_err());
        assert!(parse(&vec![b' '; MAX_BYTES + 1]).is_err());
        assert!(parse(b"username:s:user").is_err());
    }
    #[test]
    fn warns_without_values_and_never_imports_secrets() {
        let imported = parse(b"full address:s:host\nusername:s:user\npassword 51:b:secret\nsignature:s:secret\nalternate shell:s:secret\n").unwrap();
        assert_eq!(imported.warnings.len(), 2);
        assert!(!format!("{:?}", imported).contains("secret"));
        assert!(imported.profile.load_balance_info.is_empty());
    }
    #[test]
    fn gateway_usage_and_ipv6() {
        for method in [0, 4] {
            let text = format!(
                "full address:s:[::1]\ngatewayhostname:s:gateway\ngatewayusagemethod:i:{method}"
            );
            assert!(parse(text.as_bytes()).unwrap().profile.gateway.is_empty());
        }
        let fallback =
            parse(b"full address:s:host\nusername:s:user\ngatewayusername:s:user\ngatewayhostname:s:gateway\ngatewayusagemethod:i:2")
                .unwrap();
        assert_eq!(fallback.warnings.len(), 1);
        assert_eq!(fallback.profile.gateway, "gateway");
        assert_eq!(address_with_port("::1", "3389").unwrap(), "[::1]:3389");
        assert_eq!(
            address_with_port("[::1]:3389", "3389").unwrap(),
            "[::1]:3389"
        );
        for invalid in ["host:", "[::1]bad", "host/path", ":3389", "host:abc"] {
            assert!(address_with_port(invalid, "").is_err());
        }
    }

    #[test]
    fn missing_accounts_are_reported_without_guessing_credentials() {
        let imported = parse(b"full address:s:host\ngatewayhostname:s:gateway.example\ngatewayusagemethod:i:2\ngatewaycredentialssource:i:0\npromptcredentialonce:i:1").unwrap();
        assert_eq!(imported.profile.gateway, "gateway.example");
        assert!(imported.profile.username.is_empty());
        assert!(imported.profile.gateway_username.is_empty());
        assert!(imported.profile.gateway_domain.is_empty());
        assert!(
            imported
                .warnings
                .iter()
                .any(|warning| warning.starts_with("Remote username was not included"))
        );
        assert!(
            imported
                .warnings
                .iter()
                .any(|warning| warning.starts_with("Gateway username was not included"))
        );
        let direct = parse(b"full address:s:host\nusername:s:user").unwrap();
        assert!(direct.warnings.is_empty());
    }
}
