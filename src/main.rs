#[cfg(not(target_os = "linux"))]
compile_error!("tin supports Linux only");

mod connection;
mod credentials;
mod desktop;
mod file_picker;
mod input;
mod launcher;
mod logo;
mod profiles;
mod profiles_ui;
mod rdp;
mod system_font;
mod theme;
mod ui;
mod workflow;
use workflow::{NameEdit, NameEditKind, PendingAction, Snapshot};

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::Duration;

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

struct Tin {
    store: profiles::Store,
    launcher_error: Option<String>,
    storage_error: Option<String>,
    pending_focus: [gpui::FocusHandle; 3],
    deferred_warning: Option<String>,
    keyring_may_exist: bool,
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
    import_warnings: Vec<String>,
    _input_observers: Vec<gpui::Subscription>,
    active_tab: ui::SettingsTab,
    desktop: desktop::Desktop,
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
    credentials_busy: bool,
    status: String,
    is_error: bool,
    session: Option<Arc<AtomicBool>>,
}

struct WorkerDone(Arc<AtomicBool>);

impl Drop for WorkerDone {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

impl Tin {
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
        let active_tab = if profile.server.is_empty() {
            ui::SettingsTab::Network
        } else {
            ui::SettingsTab::Credentials
        };
        let storage_error = is_error.then(|| status.clone());
        let store_same_password = store.active().same_password;
        let mut view = Self {
            store,
            launcher_error,
            storage_error,
            pending_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            deferred_warning: None,
            keyring_may_exist: true,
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
            import_warnings: vec![],
            _input_observers: vec![],
            active_tab,
            desktop: profile.desktop,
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
            credentials_busy: false,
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
        .map(|input| cx.observe(input, |_, _, cx| cx.notify()))
        .collect();
        view.clean_snapshot = Some(view.snapshot(cx));
        if load_credentials {
            view.load_passwords(identity, cx);
        }
        view
    }

    fn load_passwords(&mut self, identity: String, cx: &mut Context<Self>) {
        self.credentials_busy = true;
        self.status = "Checking the Linux keyring… You may be asked to unlock it.".into();
        let profile_id = self.store.active_id.clone();
        let key = credentials::key(&profile_id);
        let task = cx.read_credentials(&key);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.credentials_busy = false;
                if this.store.active_id != profile_id || credentials::identity(&this.profile(cx)) != identity {
                    cx.notify(); return;
                }
                this.keyring_may_exist = !matches!(&result, Ok(None));
                match result {
                    Ok(Some((account, bytes))) if account == credentials::ACCOUNT => {
                        match credentials::SavedPasswords::decode(&bytes) {
                            Ok(saved) if saved.identity == identity => {
                                this.password.update(cx, |input, cx| input.set_value(saved.password, cx));
                                this.gateway_password.update(cx, |input, cx| input.set_value(saved.gateway_password, cx));
                                this.same_password = saved.same_password;
                                this.remember_password = true;
                                this.status.clear();
                                this.is_error = false;
                            }
                            Ok(_) => {
                                this.status = "Saved passwords belong to different connection details. Enter your password and save again.".into();
                                this.is_error = false;
                            }
                            Err(error) => { this.status = error; this.is_error = true; }
                        }
                    }
                    Ok(_) => {
                        this.status = "Settings loaded. Enter your password to connect.".into();
                        this.is_error = false;
                    }
                    Err(_) => {
                        this.status = "Could not read the Linux keyring. Unlock your Secret Service keyring, or enter your password manually.".into();
                        this.is_error = true;
                    }
                }
                this.clean_snapshot = Some(this.snapshot(cx));
                if let Some(warning) = this.deferred_warning.take() {
                    this.status = warning; this.is_error = true;
                }
                cx.notify();
            });
        }).detach();
    }

    fn profile(&self, cx: &App) -> Profile {
        Profile {
            desktop: self.desktop,
            server: self.server.read(cx).value(),
            username: self.username.read(cx).value(),
            gateway: self.gateway.read(cx).value(),
            gateway_username: self.gateway_username.read(cx).value(),
            gateway_domain: self.gateway_domain.read(cx).value(),
            load_balance_info: self.load_balance_info.read(cx).value(),
        }
    }

    fn connect(&mut self, _: &Connect, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.is_some()
            || self.credentials_busy
            || self.dialog_busy
            || self.pending_action.is_some()
            || self.name_edit.is_some()
        {
            return;
        }
        let profile = self.profile(cx);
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
        if !profile.gateway.is_empty() && gateway_password.contains(',') {
            self.select_tab(ui::SettingsTab::Credentials, window, cx);
            self.status = "Gateway passwords containing commas are not supported yet.".into();
            self.is_error = true;
            cx.notify();
            return;
        }

        if !self.remember_password {
            self.password
                .update(cx, |input, cx| input.clear(window, cx));
            self.gateway_password
                .update(cx, |input, cx| input.clear(window, cx));
        }
        const STARTING: &str = "Starting FreeRDP…";
        self.status = STARTING.into();
        self.is_error = false;
        let stop = Arc::new(AtomicBool::new(false));
        self.session = Some(stop.clone());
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
        let (sender, receiver) = mpsc::channel();
        // Keep all process I/O and waiting off the UI thread. The worker also
        // reaps the process when the launcher closes or Disconnect is pressed.
        let completed = WorkerDone(done);
        let worker = std::thread::Builder::new().name("tin-freerdp".into()).spawn(move || {
            let _completed = completed;
            let mut child = match connection::connect(profile, password, gateway_password) {
                Ok(child) => child,
                Err(error) => { let _ = sender.send((error, true, true)); return; }
            };
            let _ = sender.send((String::new(), false, false));
            loop {
                if stop.load(Ordering::Relaxed) {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = sender.send(("Disconnected.".into(), false, true));
                    return;
                }
                match child.try_wait() {
                    Ok(Some(status)) => {
                        let success = status.success();
                        let message = if success { "Session ended.".into() } else {
                            format!("FreeRDP exited ({status}). Check credentials, network, and certificate trust. Output is not retained.")
                        };
                        let _ = sender.send((message, !success, true));
                        return;
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                    Err(error) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = sender.send((format!("Could not monitor FreeRDP: {error}"), true, true));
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
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                match receiver.try_recv() {
                    Ok((message, error, finished)) => {
                        if this
                            .update(cx, |this, cx| {
                                if finished {
                                    this.session = None;
                                    this.status = message;
                                    this.is_error = error;
                                } else if this.status == STARTING {
                                    this.status.clear();
                                }
                                cx.notify();
                            })
                            .is_err()
                            || finished
                        {
                            break;
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        if this.upgrade().is_none() {
                            break;
                        }
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        let _ = this.update(cx, |this, cx| {
                            this.session = None;
                            this.status = "Connection worker stopped unexpectedly.".into();
                            this.is_error = true;
                            cx.notify();
                        });
                        break;
                    }
                }
            }
        })
        .detach();
        cx.notify();
    }
}

impl Drop for Tin {
    fn drop(&mut self) {
        if let Some(stop) = &self.session {
            stop.store(true, Ordering::Relaxed);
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
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(980.), px(740.)), cx);
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(780.), px(620.))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("tin · FreeRDP".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(Tin::new);
                window
                    .observe_window_appearance(|window, cx| {
                        if cx.global::<launcher::Settings>().theme == theme::Theme::System {
                            window.refresh();
                        }
                    })
                    .detach();
                let weak = view.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    weak.update(cx, |view, cx| view.request_close(window, cx))
                        .unwrap_or(true)
                });
                view
            },
        );
        cx.spawn(async move |cx| match window.await {
            Ok(window) => {
                let _ = window.update(cx, |view, window, cx| {
                    let input = if view.server.read(cx).value().is_empty() {
                        &view.server
                    } else {
                        &view.password
                    };
                    window.focus(&input.focus_handle(cx), cx);
                });
                cx.update(|cx| cx.activate(true));
            }
            Err(error) => {
                eprintln!("Could not open tin: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}
