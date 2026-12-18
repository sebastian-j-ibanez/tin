#[cfg(not(target_os = "linux"))]
compile_error!("tin supports Linux only");

mod connection;
mod credentials;
mod desktop;
mod file_picker;
mod gateway;
mod input;
mod launcher;
mod logo;
mod profiles;
mod profiles_ui;
mod rdp;
mod system_font;
mod theme;
mod tray;
mod ui;
mod workflow;
use workflow::{NameEdit, NameEditKind, PendingAction, Snapshot};

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use connection::Profile;
use gpui::{
    App, Bounds, Context, Entity, Focusable, KeyBinding, Window, WindowBounds, WindowOptions,
    actions, prelude::*, px, size,
};
use input::TextInput;

actions!(
    tin,
    [
        Connect,
        Quit,
        NetworkTab,
        DesktopTab,
        LauncherTab,
        CredentialsTab,
        NextTab,
        PreviousTab,
        Save,
        ConfirmName,
        CancelName
    ]
);

#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyringState {
    Idle,
    Reading,
    Updating,
}

struct Tin {
    store: profiles::Store,
    launcher_error: Option<String>,
    storage_error: Option<String>,
    pending_focus: [gpui::FocusHandle; 3],
    deferred_warning: Option<String>,
    // Set only for credentials actually loaded or successfully saved for this account.
    loaded_identity: Option<String>,
    clean_snapshot: Option<Snapshot>,
    name_edit: Option<NameEdit>,
    name_input: Entity<TextInput>,
    context_profile: Option<String>,
    logo: Entity<logo::Logo>,
    sidebar_scroll: gpui::ScrollHandle,
    page_scroll: [gpui::ScrollHandle; ui::SettingsTab::ORDER.len()],
    scrollbar_drag: Option<(gpui::ScrollHandle, gpui::Pixels)>,
    pending_action: Option<PendingAction>,
    dialog_busy: bool,
    close_approved: bool,
    tray_available: bool,
    import_warnings: Vec<String>,
    _input_observers: Vec<gpui::Subscription>,
    active_tab: ui::SettingsTab,
    desktop: desktop::Desktop,
    gateway_options: gateway::GatewayOptions,
    focus_handle: gpui::FocusHandle,
    server: Entity<TextInput>,
    username: Entity<TextInput>,
    gateway: Entity<TextInput>,
    gateway_username: Entity<TextInput>,
    gateway_domain: Entity<TextInput>,
    load_balance_info: Entity<TextInput>,
    password: Entity<TextInput>,
    gateway_password: Entity<TextInput>,
    same_password: bool,
    remember_password: bool,
    keyring: KeyringState,
    status: String,
    is_error: bool,
    session: Option<Session>,
}

struct Session {
    stop: Arc<AtomicBool>,
    phase: Phase,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Connecting,
    WaitingForWindow,
    DetectionUnavailable,
    WindowOpen,
    Disconnecting(Instant),
}

impl Session {
    // Window presence is a UI hint, never proof of successful authentication.
    fn observe(&mut self, event: WindowEvent) -> bool {
        use Phase::*;
        self.phase = match (self.phase, event) {
            (Connecting, WindowEvent::Delayed) => WaitingForWindow,
            (Connecting | WaitingForWindow, WindowEvent::Unavailable) => DetectionUnavailable,
            (Connecting | WaitingForWindow, WindowEvent::Visible) => WindowOpen,
            _ => return false,
        };
        self.phase == WindowOpen
    }

    fn disconnect(&mut self) {
        if !self.stop.swap(true, Ordering::Relaxed) {
            self.phase = Phase::Disconnecting(Instant::now());
        }
    }
}

#[derive(Clone, Copy)]
enum WindowEvent {
    Delayed,
    Unavailable,
    Visible,
}

enum SessionEvent {
    Window(WindowEvent),
    Ended(String),
    Failed(String),
}

struct WorkerDone(Arc<AtomicBool>);

impl Drop for WorkerDone {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

impl Tin {
    fn credentials_busy(&self) -> bool {
        self.keyring != KeyringState::Idle
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let (mut store, status, is_error) = match profiles::Store::load() {
            Ok(store) => (store, String::new(), false),
            Err(error) => {
                let mut fallback = profiles::Store::default();
                if let Ok(legacy) = Profile::load() {
                    fallback.entries[0].settings = legacy;
                }
                (
                    fallback,
                    format!(
                        "Could not load profiles. Saving is disabled to protect existing data: {error}"
                    ),
                    true,
                )
            }
        };
        let (launcher, launcher_error) = launcher::Settings::load(&mut store);
        launcher.apply(cx);
        let profile = store.active().settings.clone();
        let load_credentials = !is_error && profile.validate().is_ok();
        let identity = credentials::identity(&profile);
        let storage_error = is_error.then(|| status.clone());
        let store_same_password = store.active().same_password;
        let mut view = Self {
            store,
            launcher_error,
            storage_error,
            pending_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            deferred_warning: None,
            loaded_identity: None,
            clean_snapshot: None,
            name_edit: None,
            name_input: cx.new(|cx| TextInput::new(String::new(), "Profile name", false, cx)),
            context_profile: None,
            logo: cx.new(|_| logo::Logo::default()),
            sidebar_scroll: gpui::ScrollHandle::new(),
            page_scroll: std::array::from_fn(|_| gpui::ScrollHandle::new()),
            scrollbar_drag: None,
            pending_action: None,
            dialog_busy: false,
            close_approved: false,
            tray_available: false,
            import_warnings: vec![],
            _input_observers: vec![],
            active_tab: ui::SettingsTab::Network,
            desktop: profile.desktop,
            gateway_options: profile.gateway_options,
            focus_handle: cx.focus_handle(),
            server: cx
                .new(|cx| TextInput::new(profile.server, "Remote server or host:port", false, cx)),
            username: cx.new(|cx| TextInput::new(profile.username, r"DOMAIN\username", false, cx)),
            gateway: cx
                .new(|cx| TextInput::new(profile.gateway, "Gateway host or host:port", false, cx)),
            gateway_username: cx
                .new(|cx| TextInput::new(profile.gateway_username, "Gateway username", false, cx)),
            gateway_domain: cx
                .new(|cx| TextInput::new(profile.gateway_domain, "Domain (optional)", false, cx)),
            load_balance_info: cx.new(|cx| {
                TextInput::new(
                    profile.load_balance_info,
                    "Optional routing information",
                    false,
                    cx,
                )
            }),
            password: cx.new(|cx| TextInput::new(String::new(), "Enter password", true, cx)),
            gateway_password: cx
                .new(|cx| TextInput::new(String::new(), "Gateway password", true, cx)),
            same_password: store_same_password,
            remember_password: false,
            keyring: KeyringState::Idle,
            status,
            is_error,
            session: None,
        };
        view._input_observers = [
            &view.server,
            &view.username,
            &view.gateway,
            &view.gateway_username,
            &view.gateway_domain,
            &view.load_balance_info,
            &view.password,
            &view.gateway_password,
        ]
        .into_iter()
        .map(|input| {
            cx.observe(input, |this, _, cx| {
                if this.loaded_identity.is_some() {
                    this.clear_stale_passwords(&this.profile(cx), cx);
                }
                cx.notify();
            })
        })
        .collect();
        view.clean_snapshot = Some(view.snapshot(cx));
        if load_credentials {
            view.load_passwords(identity, cx);
        }
        view
    }

    fn load_passwords(&mut self, identity: String, cx: &mut Context<Self>) {
        self.keyring = KeyringState::Reading;
        let profile_id = self.store.active_id.clone();
        let key = credentials::key(&profile_id);
        let task = cx.read_credentials(&key);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.keyring = KeyringState::Idle;
                if this.store.active_id != profile_id {
                    cx.notify();
                    return;
                }
                // The form stays editable during reads. Session-only passwords
                // are excluded from dirty(), so check those fields explicitly.
                let untouched = !this.dirty(cx)
                    && credentials::identity(&this.profile(cx)) == identity
                    && this.password.read(cx).value().is_empty()
                    && this.gateway_password.read(cx).value().is_empty();
                match credentials::SavedPasswords::from_read(result, &identity, untouched) {
                    Ok(Some(saved)) => {
                        this.password
                            .update(cx, |input, cx| input.set_value(saved.password, cx));
                        this.gateway_password
                            .update(cx, |input, cx| input.set_value(saved.gateway_password, cx));
                        this.same_password = saved.same_password;
                        this.loaded_identity = Some(identity);
                        this.remember_password = true;
                        this.clean_snapshot = Some(this.snapshot(cx));
                    }
                    Ok(None) => {}
                    Err(error) => {
                        this.status = error;
                        this.is_error = true;
                    }
                }
                if let Some(warning) = this.deferred_warning.take() {
                    this.status = warning;
                    this.is_error = true;
                }
                cx.notify();
            });
        })
        .detach();
    }

    // Also checked synchronously by Save and Connect (including tray actions).
    // An input notification might still be queued when either is requested.
    fn clear_stale_passwords(&mut self, profile: &Profile, cx: &mut Context<Self>) -> bool {
        if !credentials::binding_changed(self.loaded_identity.as_deref(), profile) {
            return false;
        }
        self.loaded_identity = None;
        self.remember_password = false;
        for input in [&self.password, &self.gateway_password] {
            input.update(cx, |input, cx| input.set_value(String::new(), cx));
        }
        self.status = "Connection details changed. Enter passwords for this account. Saved passwords are unchanged.".into();
        self.is_error = false;
        cx.notify();
        true
    }

    fn profile(&self, cx: &App) -> Profile {
        Profile {
            desktop: self.desktop,
            gateway_options: self.gateway_options,
            server: self.server.read(cx).value(),
            username: self.username.read(cx).value(),
            gateway: self.gateway.read(cx).value(),
            gateway_username: self.gateway_username.read(cx).value(),
            gateway_domain: self.gateway_domain.read(cx).value(),
            load_balance_info: self.load_balance_info.read(cx).value(),
        }
    }

    fn disconnect(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &mut self.session {
            session.disconnect();
            self.status.clear();
            self.is_error = false;
            cx.notify();
        }
    }

    fn connect(&mut self, _: &Connect, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.is_some()
            || self.credentials_busy()
            || self.dialog_busy
            || self.pending_action.is_some()
            || self.name_edit.is_some()
        {
            return;
        }
        let profile = self.profile(cx);
        if self.clear_stale_passwords(&profile, cx) {
            return;
        }
        if let Err(error) = profile.validate() {
            self.status = error;
            self.is_error = true;
            cx.notify();
            return;
        }
        let password = self.password.read(cx).value();
        let gateway_password = if self.same_password {
            password.clone()
        } else {
            self.gateway_password.read(cx).value()
        };
        if password.is_empty() || (!profile.gateway.is_empty() && gateway_password.is_empty()) {
            self.select_tab(ui::SettingsTab::Credentials, window, cx);
            self.status = "Enter both passwords, or use the same password for the gateway.".into();
            self.is_error = true;
            cx.notify();
            return;
        }
        if !self.remember_password {
            for input in [&self.password, &self.gateway_password] {
                input.update(cx, |input, cx| input.clear(window, cx));
            }
        }
        self.status.clear();
        self.is_error = false;
        let stop = Arc::new(AtomicBool::new(false));
        self.session = Some(Session {
            stop: stop.clone(),
            phase: Phase::Connecting,
        });
        let done = Arc::new(AtomicBool::new(false));
        let quit_stop = stop.clone();
        let quit_done = done.clone();
        App::on_app_quit(cx, move |cx| {
            quit_stop.store(true, Ordering::Relaxed);
            let done = quit_done.clone();
            let executor = cx.background_executor().clone();
            async move {
                // Give the process worker time to kill and reap the child before
                // GPUI exits; merely dropping a thread handle doesn't stop it.
                while !done.load(Ordering::Acquire) {
                    executor.timer(Duration::from_millis(10)).await;
                }
            }
        })
        .detach();
        let (sender, receiver) = async_channel::unbounded();
        // Keep all process I/O and waiting off the UI thread. The worker also
        // reaps the process when the launcher quits or Disconnect is pressed.
        let executor = cx.background_executor().clone();
        let completed = WorkerDone(done.clone());
        let worker = std::thread::Builder::new()
            .name("tin-freerdp".into())
            .spawn(move || {
                let _completed = completed;
                let (mut child, mut diagnostics) =
                    match connection::connect(profile, password, gateway_password) {
                        Ok(child) => child,
                        Err(error) => {
                            let _ = sender.try_send(SessionEvent::Failed(error));
                            return;
                        }
                    };
                // Observe startup independently so an unresponsive display cannot
                // prevent the process worker from killing and reaping FreeRDP.
                let observer = sender.clone();
                let pid = child.id();
                executor
                    .clone()
                    .spawn(async move {
                        let window_seen = connection::wait_for_window(pid, &done, &executor).await;
                        if !done.load(Ordering::Acquire) {
                            let event = if window_seen {
                                WindowEvent::Visible
                            } else {
                                WindowEvent::Unavailable
                            };
                            let _ = observer.try_send(SessionEvent::Window(event));
                        }
                    })
                    .detach();
                // Independent of X11 replies, which can themselves stall.
                let mut deadline = Some(Instant::now() + Duration::from_secs(20));
                loop {
                    if stop.load(Ordering::Relaxed) {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = sender.try_send(SessionEvent::Ended("Disconnected.".into()));
                        return;
                    }
                    if deadline.is_some_and(|time| Instant::now() >= time) {
                        deadline = None;
                        let _ = sender.try_send(SessionEvent::Window(WindowEvent::Delayed));
                    }
                    diagnostics.drain();
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            let event = if status.success() {
                                SessionEvent::Ended("Session ended.".into())
                            } else {
                                SessionEvent::Failed(diagnostics.failure(status))
                            };
                            let _ = sender.try_send(event);
                            return;
                        }
                        Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                        Err(error) => {
                            let _ = child.kill();
                            let _ = child.wait();
                            let _ = sender.try_send(SessionEvent::Failed(format!(
                                "Could not monitor FreeRDP: {error}"
                            )));
                            return;
                        }
                    }
                }
            });
        if let Err(error) = worker {
            self.session = None;
            self.status = format!("Could not start connection worker: {error}");
            self.is_error = true;
            cx.notify();
            return;
        }
        let launcher = window.window_handle();
        cx.spawn(async move |this, cx| {
            let result = loop {
                match receiver.recv().await {
                    Ok(SessionEvent::Window(event)) => {
                        let Ok(hide) = this.update(cx, |this, cx| {
                            let visible = this.session.as_mut().is_some_and(|s| s.observe(event));
                            cx.notify();
                            visible
                                && this.tray_available
                                && this.pending_action.is_none()
                                && !this.dialog_busy
                                && this.name_edit.is_none()
                                && cx
                                    .global::<launcher::Settings>()
                                    .minimize_to_tray_on_connect
                        }) else {
                            return;
                        };
                        if hide {
                            let _ = launcher.update(cx, |_, window, _| window.remove_window());
                        }
                    }
                    Ok(SessionEvent::Ended(message)) => break (message, false),
                    Ok(SessionEvent::Failed(error)) => break (error, true),
                    Err(_) => break ("Connection worker stopped unexpectedly.".into(), true),
                }
            };
            // Show at least three dots on a fast disconnect. This only delays
            // resetting the button, never stopping or reaping the child.
            if !result.1
                && let Ok(Some(Phase::Disconnecting(since))) =
                    this.read_with(cx, |this, _| this.session.as_ref().map(|s| s.phase))
            {
                let remaining = Duration::from_millis(320).saturating_sub(since.elapsed());
                cx.background_executor().timer(remaining).await;
            }
            let _ = this.update(cx, |this, cx| {
                this.session = None;
                (this.status, this.is_error) = result;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Drop for Tin {
    fn drop(&mut self) {
        if let Some(session) = &self.session {
            session.stop.store(true, Ordering::Relaxed);
        }
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        cx.text_system()
            .add_fonts(vec![
                std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/NotoSans-Regular.ttf")),
                std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/NotoSans-SemiBold.ttf")),
                std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/Lilex-Variable.ttf")),
            ])
            .expect("bundled launcher fonts must load");
        TextInput::bind_keys(cx);
        cx.bind_keys([
            KeyBinding::new("enter", Connect, Some("Tin")),
            KeyBinding::new("ctrl-enter", Connect, Some("Tin")),
            KeyBinding::new("ctrl-q", Quit, None),
            KeyBinding::new("ctrl-1", NetworkTab, Some("Tin")),
            KeyBinding::new("ctrl-2", CredentialsTab, Some("Tin")),
            KeyBinding::new("ctrl-3", DesktopTab, Some("Tin")),
            KeyBinding::new("ctrl-4", LauncherTab, Some("Tin")),
            KeyBinding::new("ctrl-tab", NextTab, Some("Tin")),
            KeyBinding::new("ctrl-shift-tab", PreviousTab, Some("Tin")),
            KeyBinding::new("ctrl-s", Save, Some("Tin")),
            KeyBinding::new("tab", input::FocusNext, Some("Tin")),
            KeyBinding::new("shift-tab", input::FocusPrevious, Some("Tin")),
            KeyBinding::new("enter", ui::Activate, Some("Button")),
            KeyBinding::new("space", ui::Activate, Some("Button")),
            KeyBinding::new("enter", ConfirmName, Some("ProfileName")),
            KeyBinding::new("escape", CancelName, Some("ProfileName")),
            KeyBinding::new("escape", CancelName, Some("Tin")),
        ]);
        let view = cx.new(Tin::new);
        cx.spawn(async move |cx| tray::run(view, cx).await).detach();
    });
}

async fn open_launcher(
    view: Entity<Tin>,
    cx: &mut gpui::AsyncApp,
) -> Option<gpui::WindowHandle<Tin>> {
    let window = cx.update(|cx| {
        let tone = tray::Tone::current(cx);
        let bounds = Bounds::centered(None, size(px(980.), px(740.)), cx);
        cx.open_window(
            WindowOptions {
                app_id: Some(tone.app_id().into()),
                icon: Some(Arc::new(tone.icon(128))),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(780.), px(620.))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("tin · FreeRDP".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                window
                    .observe_window_appearance(|window, cx| {
                        if cx.global::<launcher::Settings>().theme == theme::Theme::System {
                            window.refresh();
                        }
                    })
                    .detach();
                let weak = view.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    weak.update(cx, |view, cx| {
                        view.tray_available || view.request_close(window, cx)
                    })
                    .unwrap_or(true)
                });
                view
            },
        )
    });
    match window.await {
        Ok(window) => {
            let _ = window.update(cx, |view, window, cx| {
                let focus = if view.confirming_delete() {
                    view.pending_focus[0].clone()
                } else if view.pending_action.is_some() {
                    view.pending_focus[2].clone()
                } else if view.name_edit.is_some() {
                    view.name_input.focus_handle(cx)
                } else {
                    match view.active_tab {
                        ui::SettingsTab::Network => view.server.focus_handle(cx),
                        ui::SettingsTab::Credentials => view.password.focus_handle(cx),
                        _ => view.focus_handle.clone(),
                    }
                };
                window.focus(&focus, cx);
            });
            cx.update(|cx| cx.activate(true));
            Some(window)
        }
        Err(error) => {
            eprintln!("Could not open tin: {error}");
            cx.update(|cx| cx.quit());
            None
        }
    }
}

#[cfg(test)]
mod session_tests {
    use super::*;

    #[test]
    fn only_a_window_can_trigger_minimization() {
        let mut session = Session {
            stop: Arc::new(AtomicBool::new(false)),
            phase: Phase::Connecting,
        };
        assert!(!session.observe(WindowEvent::Delayed));
        assert!(session.phase == Phase::WaitingForWindow);
        assert!(session.observe(WindowEvent::Visible));
        assert!(!session.observe(WindowEvent::Delayed));
        assert!(session.phase == Phase::WindowOpen);
        session.phase = Phase::Connecting;
        assert!(!session.observe(WindowEvent::Unavailable));
        assert!(!session.observe(WindowEvent::Delayed));
        assert!(session.phase == Phase::DetectionUnavailable);
        session.disconnect();
        assert!(session.stop.load(Ordering::Relaxed));
    }

    #[test]
    fn startup_cannot_undo_disconnect() {
        let mut session = Session {
            stop: Arc::new(AtomicBool::new(false)),
            phase: Phase::Connecting,
        };
        session.disconnect();
        let stopping = session.phase;
        assert!(matches!(stopping, Phase::Disconnecting(_)));
        assert!(session.stop.load(Ordering::Relaxed));
        for event in [
            WindowEvent::Delayed,
            WindowEvent::Unavailable,
            WindowEvent::Visible,
        ] {
            assert!(!session.observe(event));
        }
        session.disconnect();
        assert!(session.phase == stopping);
    }
}
