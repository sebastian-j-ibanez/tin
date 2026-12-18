use crate::{
    Connect, PendingAction, Phase, Tin,
    launcher::{IconColor, Settings},
    open_launcher,
    theme::Theme,
};
use gpui::{AsyncApp, Entity, QuitMode};
use ksni::{MenuItem, Tray, TrayMethods, menu::StandardItem};
use resvg::{tiny_skia, usvg};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Light,
    Dark,
}

impl Tone {
    fn resolve(choice: IconColor, appearance: gpui::WindowAppearance) -> Self {
        match choice {
            IconColor::Light => Self::Light,
            IconColor::Dark => Self::Dark,
            IconColor::System if Theme::System.is_dark(appearance) => Self::Light,
            IconColor::System => Self::Dark,
        }
    }

    pub fn current(cx: &gpui::App) -> Self {
        Self::resolve(cx.global::<Settings>().icon_color, cx.window_appearance())
    }

    pub fn app_id(self) -> &'static str {
        match self {
            Self::Light => "tin-rdp-light",
            Self::Dark => "tin-rdp-dark",
        }
    }

    pub fn icon(self, size: u32) -> image::RgbaImage {
        let tree = usvg::Tree::from_data(
            include_bytes!("../assets/tin-logo.svg"),
            &Default::default(),
        )
        .expect("bundled tin logo");
        let mut pixels = tiny_skia::Pixmap::new(size, size).unwrap();
        let scale = size as f32 / tree.size().width();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixels.as_mut(),
        );
        let [r, g, b] = match self {
            Self::Light => [0xf2, 0xf5, 0xf9],
            Self::Dark => [0x11, 0x14, 0x18],
        };
        image::RgbaImage::from_fn(size, size, |x, y| {
            image::Rgba([r, g, b, pixels.pixel(x, y).unwrap().alpha()])
        })
    }

    fn apply(self, window: &mut gpui::Window) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        window.set_app_id(self.app_id());
        // GPUI accepts X11 icon pixels only at window creation.
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let id = match handle.as_raw() {
            RawWindowHandle::Xcb(h) => h.window.get(),
            RawWindowHandle::Xlib(h) => h.window as u32,
            _ => return,
        };
        if let Err(error) = self.update_x11(id) {
            eprintln!("Could not change X11 icon: {error}");
        }
    }

    fn update_x11(self, id: u32) -> Result<(), Box<dyn std::error::Error>> {
        use x11rb::{
            protocol::xproto::{AtomEnum, ConnectionExt, PropMode},
            wrapper::ConnectionExt as _,
        };
        let (conn, _) = x11rb::connect(None)?;
        let atom = conn.intern_atom(false, b"_NET_WM_ICON")?.reply()?.atom;
        let mut data = vec![128, 128];
        data.extend(self.icon(128).pixels().map(|pixel| {
            let [r, g, b, a] = pixel.0;
            u32::from_be_bytes([a, r, g, b])
        }));
        conn.change_property32(PropMode::REPLACE, id, atom, AtomEnum::CARDINAL, &data)?
            .check()?;
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Command {
    Show,
    Connect,
    Disconnect,
    Quit,
    Offline,
    Online,
    PhaseChanged(Option<Phase>),
}

impl Command {
    fn enabled(self, phase: Option<Phase>) -> bool {
        match self {
            Self::Connect => phase.is_none(),
            Self::Disconnect => matches!(
                phase,
                Some(
                    Phase::Connecting
                        | Phase::WaitingForWindow
                        | Phase::DetectionUnavailable
                        | Phase::WindowOpen
                )
            ),
            _ => true,
        }
    }
}

struct Indicator {
    tx: async_channel::Sender<Command>,
    tone: Tone,
    phase: Option<Phase>,
}

impl Indicator {
    fn send(&self, command: Command) {
        if command.enabled(self.phase) {
            let _ = self.tx.try_send(command);
        }
    }
}

impl Tray for Indicator {
    fn id(&self) -> String {
        "tin".into()
    }
    fn title(&self) -> String {
        "tin".into()
    }
    fn activate(&mut self, _: i32, _: i32) {
        self.send(Command::Show);
    }
    fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
        self.send(Command::Offline);
        true
    }
    fn watcher_online(&self) {
        self.send(Command::Online);
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [16, 22, 24, 32, 48, 64]
            .into_iter()
            .map(|size| {
                let mut data = self.tone.icon(size).into_raw();
                // StatusNotifierItem uses network-order ARGB.
                for pixel in data.chunks_exact_mut(4) {
                    pixel.rotate_right(1);
                }
                ksni::Icon {
                    width: size as i32,
                    height: size as i32,
                    data,
                }
            })
            .collect()
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        [
            ("Connect", Command::Connect),
            ("Disconnect", Command::Disconnect),
            ("Quit", Command::Quit),
        ]
        .into_iter()
        .map(|(label, command)| {
            StandardItem {
                label: label.into(),
                enabled: command.enabled(self.phase),
                activate: Box::new(move |tray: &mut Self| tray.send(command)),
                ..Default::default()
            }
            .into()
        })
        .collect()
    }
}

fn set_available(view: &Entity<Tin>, available: bool, cx: &mut AsyncApp) {
    view.update(cx, |tin, cx| {
        tin.tray_available = available;
        cx.set_quit_mode(if available {
            QuitMode::Explicit
        } else {
            QuitMode::LastWindowClosed
        });
    });
}

pub async fn run(view: Entity<Tin>, cx: &mut AsyncApp) {
    let mut tone = cx.update(|cx| Tone::current(cx));
    let Some(mut launcher) = open_launcher(view.clone(), cx).await else {
        return;
    };
    let (tx, rx) = async_channel::unbounded();
    let phase = cx.update(|cx| view.read(cx).session.as_ref().map(|s| s.phase));
    let _session_subscription = cx.update(|cx| {
        let tx = tx.downgrade();
        let mut previous = phase;
        cx.observe(&view, move |view, cx| {
            let next = view.read(cx).session.as_ref().map(|s| s.phase);
            if next != previous
                && let Some(tx) = tx.upgrade()
            {
                previous = next;
                let _ = tx.try_send(Command::PhaseChanged(next));
            }
        })
    });
    let handle = (Indicator { tx, tone, phase }).spawn().await;
    let indicator = handle
        .map_err(|error| eprintln!("System tray unavailable: {error}"))
        .ok();
    let icon_handle = indicator.clone();
    // GPUI updates the application appearance even with no windows, but its
    // appearance callbacks are window-scoped. Sample the cached value only.
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(750))
                .await;
            let next = cx.update(|cx| Tone::current(cx));
            if next == tone {
                continue;
            }
            tone = next;
            for window in cx.update(|cx| cx.windows()) {
                let _ = window.update(cx, |_, window, _| tone.apply(window));
            }
            if let Some(handle) = &icon_handle {
                handle.update(|tray| tray.tone = tone).await;
            }
        }
    })
    .detach();
    let Some(indicator) = indicator else { return };
    set_available(&view, true, cx);
    // Keep the root entity alive while its native window is closed.
    loop {
        let event = rx.recv().await;
        let command = event.unwrap_or(Command::Offline);
        match command {
            Command::PhaseChanged(phase) => {
                indicator.update(|tray| tray.phase = phase).await;
                continue;
            }
            Command::Online => {
                set_available(&view, true, cx);
                continue;
            }
            Command::Offline => set_available(&view, false, cx),
            Command::Disconnect => {
                view.update(cx, Tin::disconnect);
                continue;
            }
            _ => {}
        }
        if launcher
            .update(cx, |tin, window, cx| {
                match command {
                    Command::Connect => tin.connect(&Connect, window, cx),
                    Command::Quit => tin.request_action(PendingAction::Quit, window, cx),
                    _ => {}
                }
                if !matches!(command, Command::Offline) {
                    window.activate_window();
                }
            })
            .is_err()
        {
            // Background actions need a window only for input or confirmation.
            let show = view.update(cx, |tin, cx| match command {
                Command::Quit if !tin.dirty(cx) && !tin.credentials_busy() && !tin.dialog_busy => {
                    cx.quit();
                    false
                }
                _ => true,
            });
            if show {
                let Some(window) = open_launcher(view.clone(), cx).await else {
                    return;
                };
                launcher = window;
                // Open the launcher before starting so Cancel and errors remain visible.
                let _ = launcher.update(cx, |tin, window, cx| match command {
                    Command::Connect => tin.connect(&Connect, window, cx),
                    Command::Quit => tin.request_action(PendingAction::Quit, window, cx),
                    _ => {}
                });
            }
        }
        if event.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_restores_and_menu_dispatches_only_requested_actions() {
        let (tx, rx) = async_channel::unbounded();
        let mut tray = Indicator {
            tx,
            tone: Tone::Light,
            phase: None,
        };
        tray.activate(0, 0);
        assert!(matches!(rx.try_recv(), Ok(Command::Show)));
        for (phase, connect, disconnect) in [
            (None, true, false),
            (Some(Phase::Connecting), false, true),
            (Some(Phase::WaitingForWindow), false, true),
            (Some(Phase::DetectionUnavailable), false, true),
            (Some(Phase::WindowOpen), false, true),
            (
                Some(Phase::Disconnecting(std::time::Instant::now())),
                false,
                false,
            ),
            (None, true, false),
        ] {
            tray.phase = phase;
            let mut items = Vec::new();
            for item in tray.menu() {
                let MenuItem::Standard(item) = item else {
                    panic!("unexpected tray item")
                };
                items.push((item.label, item.enabled));
                (item.activate)(&mut tray);
            }
            assert_eq!(
                items,
                [
                    ("Connect".into(), connect),
                    ("Disconnect".into(), disconnect),
                    ("Quit".into(), true),
                ]
            );
            if connect {
                assert!(matches!(rx.try_recv(), Ok(Command::Connect)));
            }
            if disconnect {
                assert!(matches!(rx.try_recv(), Ok(Command::Disconnect)));
            }
            assert!(matches!(rx.try_recv(), Ok(Command::Quit)));
            assert!(rx.is_empty());
        }
    }

    #[test]
    fn icon_contrasts_with_system_unless_overridden() {
        use gpui::WindowAppearance::*;
        assert_eq!(Tone::resolve(IconColor::System, Dark), Tone::Light);
        assert_eq!(Tone::resolve(IconColor::System, Light), Tone::Dark);
        assert_eq!(Tone::resolve(IconColor::Light, Light), Tone::Light);
        assert_eq!(Tone::resolve(IconColor::Dark, Dark), Tone::Dark);
        let light = Tone::Light.icon(32);
        let dark = Tone::Dark.icon(32);
        for (a, b) in light.pixels().zip(dark.pixels()) {
            assert_eq!(a[3], b[3]);
            assert!(a[0] > b[0]);
        }
    }

    #[test]
    fn tray_uses_window_logo_in_argb_order() {
        let (tx, _) = async_channel::unbounded();
        let icons = Indicator {
            tx,
            tone: Tone::Light,
            phase: None,
        }
        .icon_pixmap();
        assert!(!icons.is_empty());
        for pixmap in icons {
            let rgba = Tone::Light.icon(pixmap.width as u32);
            assert!(rgba.pixels().any(|p| p[3] > 0));
            assert_eq!(pixmap.data.len(), rgba.len());
            for (argb, pixel) in pixmap.data.chunks_exact(4).zip(rgba.pixels()) {
                let [r, g, b, a] = pixel.0;
                assert_eq!(argb, [a, r, g, b]);
            }
        }
    }
}
