//! Settings layout. Connection state and credential handling live in `main`.
use gpui::{
    Animation, AnimationExt, Context, Entity, Focusable, Window, div, prelude::*, px, rgb, svg,
};

use crate::{
    Connect, CredentialsTab, DesktopTab, LauncherTab, NetworkTab, NextTab, Phase, PreviousTab,
    Save, Tin,
    desktop::{Audio, DesktopSize, Direction},
    input::TextInput,
    profiles_ui::ProfileDrag,
};

use crate::{
    launcher::{IconColor, LauncherFont, Settings},
    theme::{Palette, Theme, palette},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Network,
    Credentials,
    Desktop,
    Launcher,
}

impl SettingsTab {
    pub(crate) const ORDER: [Self; 4] = [
        Self::Network,
        Self::Credentials,
        Self::Desktop,
        Self::Launcher,
    ];

    fn cycle(self, backwards: bool) -> Self {
        let count = Self::ORDER.len();
        let step = if backwards { count - 1 } else { 1 };
        Self::ORDER[(self as usize + step) % count]
    }

    fn title(self) -> &'static str {
        match self {
            Self::Network => "Network",
            Self::Desktop => "Desktop",
            Self::Launcher => "Launcher",
            Self::Credentials => "Credentials",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Network => "Choose your remote machine and gateway.",
            Self::Desktop => "Display, sound, and session behavior.",
            Self::Launcher => "Changes save automatically and apply to all profiles.",
            Self::Credentials => "Manage your accounts and passwords.",
        }
    }

    fn icon(self) -> &'static [u8] {
        match self {
            Self::Network => include_bytes!("../assets/icons/network.svg"),
            Self::Desktop => include_bytes!("../assets/icons/monitor.svg"),
            Self::Launcher => include_bytes!("../assets/icons/launcher.svg"),
            Self::Credentials => include_bytes!("../assets/icons/key-round.svg"),
        }
    }
}

pub(crate) fn icon(colors: &'static Palette, data: &'static [u8]) -> gpui::Svg {
    // GPUI's Svg::paint reads its own style.text.color and skips painting
    // when it is absent; unlike text, SVGs cannot rely on inherited color.
    svg()
        .data(data)
        .size(px(18.))
        .flex_shrink_0()
        .text_color(rgb(colors.muted))
}

gpui::actions!(tin_buttons, [Activate]);

pub(crate) fn button(
    id: impl Into<gpui::ElementId>,
    cx: &mut Context<Tin>,
    activate: impl Fn(&mut Tin, &mut Window, &mut Context<Tin>) + Copy + 'static,
) -> gpui::Stateful<gpui::Div> {
    let colors = palette(cx);
    div()
        .id(id)
        .key_context("Button")
        .tab_index(0)
        .cursor_pointer()
        .focus(move |style| style.border_color(rgb(colors.accent)).bg(rgb(colors.focus)))
        .on_click(cx.listener(move |this, _, window, cx| activate(this, window, cx)))
        .on_action(cx.listener(move |this, _: &Activate, window, cx| {
            cx.stop_propagation();
            activate(this, window, cx);
        }))
}

fn throbber(color: u32) -> impl IntoElement {
    // Clockwise around a two-column, three-row braille cell.
    let animation = Animation::new(std::time::Duration::from_millis(600))
        .repeat()
        .with_steps(6);
    div().flex().gap(px(2.)).flex_shrink_0().with_animation(
        "session-progress",
        animation,
        move |cell, progress| {
            let head = (progress * 6.).round() as usize;
            cell.children([[0, 5, 4], [1, 2, 3]].map(|column| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(column.map(|index| {
                        let age = (head + 6 - index) % 6;
                        div()
                            .size(px(4.))
                            .rounded_full()
                            .bg(rgb(color))
                            .opacity([1., 0.82, 0.64, 0.46, 0.32, 0.22][age])
                    }))
            }))
        },
    )
}

fn field(
    colors: &'static Palette,
    label: &'static str,
    input: &Entity<TextInput>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .w_full()
        .min_w_0()
        .child(
            div()
                .text_size(px(12.))
                .text_color(rgb(colors.muted))
                .child(label),
        )
        .child(input.clone())
}

fn section(colors: &'static Palette, title: &'static str) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_4()
        .p_5()
        .rounded_lg()
        .border_1()
        .border_color(rgb(colors.border))
        .bg(rgb(colors.panel))
        .child(
            div()
                .text_size(px(13.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(title),
        )
}

fn note(colors: &'static Palette, text: &'static str) -> gpui::Div {
    div()
        .text_size(px(11.))
        .line_height(px(18.))
        .text_color(rgb(colors.muted))
        .child(text)
}

fn desktop_sizes(saved: DesktopSize) -> (Vec<DesktopSize>, Vec<DesktopSize>) {
    use DesktopSize::{Percent, Pixels};
    let mut percentages = vec![Percent(75), Percent(90), Percent(100)];
    let mut resolutions = vec![
        Pixels(1280, 720),
        Pixels(1920, 1080),
        Pixels(2560, 1440),
        Pixels(3840, 2160),
    ];
    // Keep imported sizes available even after the user selects a preset.
    let row = match saved {
        Percent(_) => &mut percentages,
        Pixels(_, _) => &mut resolutions,
    };
    if !row.contains(&saved) {
        row.push(saved);
    }
    (percentages, resolutions)
}

fn choices<T: Copy + Eq + 'static, L: Into<gpui::SharedString>>(
    label: &'static str,
    current: T,
    options: impl IntoIterator<Item = (T, L)>,
    set: fn(&mut Tin, T, &mut Context<Tin>),
    cx: &mut Context<Tin>,
) -> gpui::Div {
    let colors = palette(cx);
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().text_color(rgb(colors.muted)).child(label))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(
                    options
                        .into_iter()
                        .enumerate()
                        .map(|(index, (value, title))| {
                            let selected = value == current;
                            let title: gpui::SharedString = title.into();
                            button((label, index), cx, move |this, _, cx| {
                                set(this, value, cx);
                                cx.notify();
                            })
                            .px_3()
                            .py_1()
                            .flex_shrink_0()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(if selected {
                                colors.accent
                            } else {
                                colors.border
                            }))
                            .bg(rgb(if selected { colors.selected } else { colors.bg }))
                            .text_color(rgb(if selected { colors.accent } else { colors.text }))
                            .hover(move |style| style.border_color(rgb(colors.accent)))
                            .child(title)
                        }),
                ),
        )
}

fn checkbox(colors: &'static Palette, checked: bool) -> impl IntoElement {
    div()
        .size(px(18.))
        .flex_shrink_0()
        .rounded_sm()
        .border_1()
        .border_color(rgb(if checked { colors.accent } else { colors.muted }))
        .bg(rgb(if checked { colors.selected } else { colors.bg }))
        .when(checked, |el| {
            el.child(
                icon(colors, include_bytes!("../assets/icons/check.svg"))
                    .size(px(16.))
                    .text_color(rgb(colors.accent)),
            )
        })
}

fn scrollbar_thumb(scroll: &gpui::ScrollHandle) -> Option<(gpui::Pixels, gpui::Pixels)> {
    thumb_geometry(
        scroll.bounds().size.height,
        scroll.max_offset().y,
        -scroll.offset().y,
    )
}

fn thumb_geometry(
    height: gpui::Pixels,
    max: gpui::Pixels,
    position: gpui::Pixels,
) -> Option<(gpui::Pixels, gpui::Pixels)> {
    if max <= px(0.) || height <= px(24.) {
        return None;
    }
    let length = (height * (height / (height + max))).max(px(24.));
    let top = (height - length) * (position / max).clamp(0., 1.);
    Some((top, length))
}

impl Tin {
    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = palette(cx);
        div()
            .w(px(224.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(colors.panel))
            .border_r_1()
            .border_color(rgb(colors.border))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(
                        div()
                            .id("sidebar-scroll")
                            .size_full()
                            .flex()
                            .flex_col()
                            .overflow_y_scroll()
                            .track_scroll(&self.sidebar_scroll)
                            .on_drag_move::<ProfileDrag>(cx.listener(
                                |this, event: &gpui::DragMoveEvent<ProfileDrag>, _, cx| {
                                    if !event.bounds.contains(&event.event.position) {
                                        return;
                                    }
                                    let y = event.event.position.y;
                                    let step = if y < event.bounds.top() + px(20.) {
                                        8.
                                    } else if y > event.bounds.bottom() - px(20.) {
                                        -8.
                                    } else {
                                        return;
                                    };
                                    let mut offset = this.sidebar_scroll.offset();
                                    offset.y += px(step);
                                    this.sidebar_scroll.set_offset(offset);
                                    cx.notify();
                                },
                            ))
                            .child(self.sidebar_content(cx)),
                    )
                    .child(Self::scrollbar(&self.sidebar_scroll, cx)),
            )
            .child(self.sidebar_footer(cx))
    }

    fn can_save_profile(&self, cx: &gpui::App) -> bool {
        !self.credentials_busy()
            && !self.dialog_busy
            && self.pending_action.is_none()
            && self.name_edit.is_none()
            && self.storage_error.is_none()
            && self.dirty(cx)
    }

    fn sidebar_footer(&self, cx: &mut Context<Self>) -> gpui::Div {
        let colors = palette(cx);
        let phase = self.session.as_ref().map(|session| session.phase);
        let running = matches!(phase, Some(Phase::WindowOpen | Phase::Disconnecting(_)));
        let startup = match phase {
            Some(Phase::Connecting) => Some("Starting FreeRDP…"),
            Some(Phase::WaitingForWindow) => {
                Some("Still waiting for the remote window. You can cancel or keep waiting.")
            }
            Some(Phase::DetectionUnavailable) => Some(
                "FreeRDP is running. Tin can’t detect its window. Check your desktop or stop FreeRDP.",
            ),
            _ => None,
        };
        let changing = matches!(phase, Some(Phase::Connecting | Phase::Disconnecting(_)));
        let busy = self.keyring == crate::KeyringState::Updating || self.dialog_busy;
        let save_button = if self.can_save_profile(cx) {
            button("save", cx, |this, window, cx| this.save(window, cx))
                .border_color(rgb(colors.border))
                .hover(|style| style.bg(rgb(colors.hover)))
        } else {
            div()
                .id("save")
                .cursor_default()
                .bg(rgb(colors.disabled_bg))
                .border_color(rgb(colors.disabled_bg))
                .text_color(rgb(colors.disabled_text))
        };
        let action_text = if busy || running {
            colors.text
        } else {
            colors.bg
        };
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_2()
            .p_4()
            .border_t_1()
            .border_color(rgb(colors.border))
            .when_some(startup, |footer, text| footer.child(note(colors, text)))
            .when(!self.status.is_empty(), |footer| {
                footer.child(
                    div()
                        .id("sidebar-status")
                        .w_full()
                        .max_h(px(102.))
                        .overflow_y_scroll()
                        .whitespace_normal()
                        .text_size(px(11.))
                        .line_height(px(17.))
                        .text_color(rgb(if self.is_error {
                            colors.error
                        } else {
                            colors.muted
                        }))
                        .child(self.status.clone()),
                )
            })
            .child(
                save_button
                    .flex()
                    .justify_center()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .child(if busy {
                        "Updating keyring…"
                    } else {
                        "Save profile"
                    }),
            )
            .child(
                button("connect", cx, |this, window, cx| {
                    if this.session.is_some() {
                        this.disconnect(cx);
                    } else {
                        this.connect(&Connect, window, cx);
                    }
                })
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(gpui::transparent_black())
                .focus(|style| style.border_color(rgb(colors.text)))
                .bg(rgb(if busy {
                    colors.border
                } else if running {
                    colors.disconnect
                } else {
                    colors.connect
                }))
                .text_color(rgb(action_text))
                .when(matches!(phase, Some(Phase::Disconnecting(_))), |button| {
                    button.cursor_default()
                })
                .when(
                    !busy && !matches!(phase, Some(Phase::Disconnecting(_))),
                    |el| el.hover(|style| style.opacity(0.85)),
                )
                .child(match phase {
                    None => "Connect",
                    Some(Phase::Connecting | Phase::WaitingForWindow) => "Connecting",
                    Some(Phase::DetectionUnavailable) => "Stop FreeRDP",
                    Some(Phase::WindowOpen) => "Disconnect",
                    Some(Phase::Disconnecting(_)) => "Disconnecting",
                })
                .when(changing, |button| button.child(throbber(action_text)))
                .when(phase.is_none(), |button| {
                    button.child(
                        icon(colors, include_bytes!("../assets/icons/arrow-up-right.svg"))
                            .text_color(rgb(action_text)),
                    )
                }),
            )
    }

    fn sidebar_content(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .p_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .pt_4()
                    .pb_6()
                    .child(self.logo.clone())
                    .child(
                        div()
                            .font_family("Lilex")
                            .text_size(px(28.))
                            .line_height(px(36.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("tin"),
                    ),
            )
            .child(self.profiles_sidebar(cx))
            .child(
                div()
                    .px_3()
                    .pb_3()
                    .text_size(px(17.))
                    .line_height(px(24.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Settings"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(SettingsTab::ORDER.map(|tab| self.navigation(tab, cx))),
            )
    }

    fn scroll_to_pointer(
        scroll: &gpui::ScrollHandle,
        y: gpui::Pixels,
        grab: gpui::Pixels,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, length)) = scrollbar_thumb(scroll) {
            let bounds = scroll.bounds();
            let fraction = (y - bounds.top() - grab) / (bounds.size.height - length);
            scroll.set_offset(gpui::point(
                px(0.),
                -scroll.max_offset().y * fraction.clamp(0., 1.),
            ));
            cx.notify();
        }
    }

    fn scrollbar(handle: &gpui::ScrollHandle, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = palette(cx);
        let scroll = handle.clone();
        let track = handle.clone();
        div()
            .absolute()
            .right_0()
            .top_0()
            .h_full()
            .w(px(12.))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    if let Some((top, length)) = scrollbar_thumb(&track) {
                        let y = event.position.y;
                        let relative = y - track.bounds().top() - top;
                        let grab = if (px(0.)..=length).contains(&relative) {
                            relative
                        } else {
                            length / 2.
                        };
                        this.scrollbar_drag = Some((track.clone(), grab));
                        Self::scroll_to_pointer(&track, y, grab, cx);
                    }
                }),
            )
            // Read the handle after layout so opening a menu updates the thumb immediately.
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        if let Some((top, length)) = scrollbar_thumb(&scroll) {
                            let thumb = gpui::Bounds::new(
                                gpui::point(bounds.left() + px(4.), bounds.top() + top),
                                gpui::size(px(4.), length),
                            );
                            window.paint_quad(
                                gpui::fill(thumb, rgb(colors.scrollbar)).corner_radii(px(2.)),
                            );
                        }
                    },
                )
                .size_full(),
            )
    }

    pub(crate) fn select_tab(
        &mut self,
        tab: SettingsTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_action.is_some()
            || self.name_edit.is_some()
            || self.dialog_busy
            || self.keyring == crate::KeyringState::Updating
        {
            return;
        }
        self.active_tab = tab;
        // Transfer focus away from hidden inputs, including their IME state.
        let focus = match tab {
            SettingsTab::Network => self.server.focus_handle(cx),
            SettingsTab::Credentials => self.username.focus_handle(cx),
            SettingsTab::Desktop | SettingsTab::Launcher => self.focus_handle.clone(),
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    fn navigation(&self, tab: SettingsTab, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let colors = palette(cx);
        let selected = self.active_tab == tab;
        button(tab.title(), cx, move |this, window, cx| {
            this.select_tab(tab, window, cx)
        })
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .py_3()
        .rounded_md()
        .cursor_pointer()
        .bg(rgb(if selected {
            colors.active_row
        } else {
            colors.panel
        }))
        .text_color(rgb(if selected { colors.text } else { colors.muted }))
        .hover(move |style| style.bg(rgb(colors.hover)).text_color(rgb(colors.text)))
        .child(icon(colors, tab.icon()).text_color(rgb(if selected {
            colors.text
        } else {
            colors.muted
        })))
        .child(div().flex_1().child(tab.title()))
    }

    fn review_page(
        &self,
        imported: &crate::rdp::ImportResult,
        error: &str,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use crate::gateway::Route;
        let colors = palette(cx);
        let p = &imported.profile;
        let route = match p.gateway_options.route {
            Route::Review => "Choose a route in Network before connecting",
            Route::DirectFirst => "Try direct first, then the gateway",
            Route::Always if p.gateway.is_empty() => "Direct connection",
            Route::Always => "Always use the gateway",
        };
        section(colors, "Connection details")
            .child(field(colors, "Profile name", &self.name_input))
            .when(!error.is_empty(), |page| {
                page.child(div().text_color(rgb(colors.error)).child(error.to_owned()))
            })
            .child(format!("Server · {}", p.server))
            .when(!p.gateway.is_empty(), |page| {
                page.child(format!("Gateway · {}", p.gateway))
            })
            .child(route)
            .child("Clipboard and file transfers off")
            .when(!imported.warnings.is_empty(), |page| {
                page.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child("Review before importing"),
                        )
                        .children(
                            imported
                                .warnings
                                .iter()
                                .map(|warning| div().whitespace_normal().child(warning.clone())),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button("accept-import", cx, Self::commit_name)
                            .px_4()
                            .py_2()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(colors.connect))
                            .bg(rgb(colors.connect))
                            .text_color(rgb(colors.bg))
                            .child("Import profile"),
                    )
                    .child(
                        button("cancel-import", cx, Self::cancel_name)
                            .px_4()
                            .py_2()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(colors.border))
                            .child("Cancel"),
                    ),
            )
    }

    fn network_page(&self, cx: &mut Context<Self>) -> gpui::Div {
        use crate::gateway::{Route, Transport};
        let colors = palette(cx);
        let options = self.gateway_options;
        let has_gateway = !self.gateway.read(cx).value().is_empty();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(section(colors, "Remote machine").child(field(
                colors,
                "Server · host or host:port",
                &self.server,
            )))
            .child(
                section(colors, "RD Gateway")
                    .child(field(
                        colors,
                        "Gateway · optional for direct connections",
                        &self.gateway,
                    ))
                    .when(has_gateway, |section| {
                        section.child(choices(
                            "Connection route",
                            options.route,
                            [(Route::Always, "Always use gateway"), (Route::DirectFirst, "Try direct first")],
                            |this, route, _| this.gateway_options.route = route,
                            cx,
                        ))
                        .child(note(colors, match options.route {
                            Route::Always => "All connections to this server go through the gateway.",
                            Route::DirectFirst => "Uses the gateway only if the direct TCP connection fails. Certificate and sign-in errors stop the attempt.",
                            Route::Review => "Choose a route before connecting. This file uses Windows gateway defaults.",
                        }))
                        .child(choices(
                            "Gateway transport",
                            options.transport,
                            [(Transport::Rpc, "RPC"), (Transport::Http, "HTTP"), (Transport::Auto, "Auto")],
                            |this, transport, _| this.gateway_options.transport = transport,
                            cx,
                        ))
                    })
                    .when(!has_gateway && options.route != Route::Always, |section| {
                        section.child(note(colors, "Enter a gateway above or confirm that tin should connect directly."))
                            .child(choices(
                                "Connection route",
                                options.route,
                                [(Route::Always, "Use direct connection")],
                                |this, route, _| this.gateway_options.route = route,
                                cx,
                            ))
                    }),
            )
            .child(
                section(colors, "Session routing")
                    .child(field(
                        colors,
                        "Load balance information",
                        &self.load_balance_info,
                    ))
                    .child(note(
                        colors,
                        "Leave empty to connect without load balance information.",
                    )),
            )
            .when(!self.import_warnings.is_empty(), |page| {
                page.child(section(colors, "Import report").children(
                    self.import_warnings.iter().map(|warning| {
                        div()
                            .text_size(px(11.))
                            .line_height(px(18.))
                            .text_color(rgb(colors.muted))
                            .child(warning.clone())
                    }),
                ))
            })
    }

    fn desktop_page(&self, cx: &mut Context<Self>) -> gpui::Div {
        let colors = palette(cx);
        let d = self.desktop;
        let directions = [
            (Direction::Off, "Off"),
            (Direction::ToRemote, "Local to remote"),
            (Direction::ToLocal, "Remote to local"),
            (Direction::Both, "Both ways"),
        ];
        let saved = self.store.active().settings.desktop;
        let (percentages, resolutions) = desktop_sizes(saved.size);
        let size_row = |label, sizes: Vec<DesktopSize>, cx: &mut Context<Self>| {
            choices(
                label,
                d.size,
                sizes
                    .into_iter()
                    .map(|size| (size, size.to_string().replace('x', "×"))),
                |this, size, _| this.desktop.size = size,
                cx,
            )
        };
        let mut scales = vec![None, Some(100), Some(125), Some(150), Some(175), Some(200)];
        if !scales.contains(&saved.scale) {
            scales.push(saved.scale);
        }

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                section(colors, "Display")
                    .child(choices(
                        "Resolution",
                        d.dynamic,
                        [(true, "Dynamic"), (false, "Fixed")],
                        |this, v, _| this.desktop.dynamic = v,
                        cx,
                    ))
                    .child(note(colors, if d.dynamic {
                        "The remote desktop resizes with the window. Choose a starting size below."
                    } else {
                        "The remote desktop keeps the selected size when you resize the window."
                    }))
                    .child(size_row(
                        if d.dynamic { "Initial size (% of local screen)" } else { "Fixed size (% of local screen)" },
                        percentages,
                        cx,
                    ))
                    .child(size_row(
                        if d.dynamic { "Initial size (pixels)" } else { "Fixed size (pixels)" },
                        resolutions,
                        cx,
                    ))
                    .child(choices(
                        "Remote scaling",
                        d.scale,
                        scales.into_iter().map(|scale| {
                            (
                                scale,
                                scale.map_or_else(|| "Default".into(), |n| format!("{n}%")),
                            )
                        }),
                        |this, v, _| this.desktop.scale = v,
                        cx,
                    )),
            )
            .child(
                section(colors, "Session")
                    .child(choices(
                        "Audio",
                        d.audio,
                        [
                            (Audio::Local, "Play locally"),
                            (Audio::Remote, "Play remotely"),
                            (Audio::Off, "Off"),
                        ],
                        |this, v, _| this.desktop.audio = v,
                        cx,
                    ))
                    .child(choices(
                        "Clipboard sharing",
                        d.clipboard,
                        directions,
                        |this, v, _| this.desktop.set_clipboard(v),
                        cx,
                    ))
                    .when(d.clipboard != Direction::Off, |section| section
                        .child(choices(
                            "Files via clipboard",
                            d.clipboard_files,
                            directions.into_iter().filter(|(dir, _)| d.clipboard.permits(*dir)),
                            |this, v, _| this.desktop.clipboard_files = v,
                            cx,
                        ))
                        .child(note(colors, "Clipboard data can include images and formatted text. File transfers require a matching sharing direction."))),
            )
    }

    fn update_launcher(&mut self, cx: &mut Context<Self>, update: impl FnOnce(&mut Settings)) {
        let mut next = *cx.global::<Settings>();
        update(&mut next);
        match next.save() {
            Ok(()) => {
                next.apply(cx);
                cx.refresh_windows();
                self.launcher_error = None;
            }
            Err(error) => self.launcher_error = Some(error),
        }
    }

    fn launcher_page(&self, cx: &mut Context<Self>) -> gpui::Div {
        let colors = palette(cx);
        let settings = *cx.global::<Settings>();
        section(colors, "Interface")
            .child(choices(
                "Appearance",
                settings.theme,
                [
                    (Theme::System, "System Default"),
                    (Theme::Dark, "Dark"),
                    (Theme::Light, "Light"),
                ],
                |this, theme, cx| this.update_launcher(cx, |settings| settings.theme = theme),
                cx,
            ))
            .child(choices(
                "Taskbar and tray icon",
                settings.icon_color,
                [
                    (IconColor::System, "System Default"),
                    (IconColor::Light, "Light"),
                    (IconColor::Dark, "Dark"),
                ],
                |this, color, cx| this.update_launcher(cx, |settings| settings.icon_color = color),
                cx,
            ))
            .child(choices(
                "Launcher font",
                settings.launcher_font,
                [
                    (LauncherFont::System, "System Default"),
                    (LauncherFont::NotoSans, "Noto Sans"),
                    (LauncherFont::Lilex, "Lilex"),
                ],
                |this, font, cx| this.update_launcher(cx, |settings| settings.launcher_font = font),
                cx,
            ))
            .child(choices(
                "Minimize to tray on connection",
                settings.minimize_to_tray_on_connect,
                [(false, "Off"), (true, "On")],
                |this, enabled, cx| {
                    this.update_launcher(cx, |settings| {
                        settings.minimize_to_tray_on_connect = enabled
                    })
                },
                cx,
            ))
            .when_some(self.launcher_error.clone(), |page, error| {
                page.child(div().text_color(rgb(colors.error)).child(error))
            })
    }

    fn credentials_page(&self, cx: &mut Context<Self>) -> gpui::Div {
        let colors = palette(cx);
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                section(colors, "Remote account")
                    .child(field(colors, "Username · DOMAIN\\username", &self.username))
                    .child(field(colors, "Password", &self.password)),
            )
            .when(!self.gateway.read(cx).value().is_empty(), |page| {
                page.child(
                    section(colors, "Gateway account")
                        .child(
                            div()
                                .flex()
                                .gap_4()
                                .child(field(colors, "Username", &self.gateway_username))
                                .child(field(colors, "Domain · optional", &self.gateway_domain)),
                        )
                        .child(
                            button("same-password", cx, |this, window, cx| {
                                this.same_password = !this.same_password;
                                this.gateway_password
                                    .update(cx, |input, cx| input.clear(window, cx));
                                cx.notify();
                            })
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(checkbox(colors, self.same_password))
                            .child("Use the same password"),
                        )
                        .when(!self.same_password, |el| {
                            el.child(field(colors, "Gateway password", &self.gateway_password))
                        }),
                )
            })
            .child(
                section(colors, "Password storage").child(
                    button("remember-password", cx, |this, _, cx| {
                        this.remember_password = !this.remember_password;
                        cx.notify();
                    })
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(checkbox(colors, self.remember_password))
                    .child("Remember in the Linux keyring"),
                ).when(self.loaded_identity.is_some() && !self.remember_password, |section| {
                    section.child(note(colors, "Saving will remove this account’s passwords from the Linux keyring."))
                }),
            )
    }
}

impl Render for Tin {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = palette(cx);
        let busy = self.keyring == crate::KeyringState::Updating || self.dialog_busy;
        let page_scroll = &self.page_scroll[self.active_tab as usize];
        let review = self.import_review();
        let page = if busy {
            div().child(note(
                colors,
                if self.keyring == crate::KeyringState::Updating {
                    "Please wait while tin updates the Linux keyring…"
                } else {
                    "Finish the open dialog to continue."
                },
            ))
        } else if let Some((imported, error)) = review {
            self.review_page(imported, error, cx)
        } else if self.naming_new_profile() {
            div().child(note(
                colors,
                "Enter a profile name in the sidebar. Press Enter to confirm or Escape to cancel.",
            ))
        } else {
            match self.active_tab {
                SettingsTab::Network => self.network_page(cx),
                SettingsTab::Desktop => self.desktop_page(cx),
                SettingsTab::Launcher => self.launcher_page(cx),
                SettingsTab::Credentials => self.credentials_page(cx),
            }
        };
        div()
            .size_full()
            .relative()
            .flex()
            .bg(rgb(colors.bg))
            .text_color(rgb(colors.text))
            .font_family(crate::launcher::active_font(cx))
            .text_size(px(12.))
            .line_height(px(20.))
            .key_context("Tin")
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(gpui::MouseButton::Left) {
                    if let Some((scroll, grab)) = &this.scrollbar_drag {
                        Self::scroll_to_pointer(scroll, event.position.y, *grab, cx);
                    }
                } else {
                    this.scrollbar_drag = None;
                }
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, _| this.scrollbar_drag = None),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, _| this.scrollbar_drag = None),
            )
            .tab_group()
            .on_action(
                cx.listener(|this, _: &crate::input::FocusNext, window, cx| {
                    if this.pending_action.is_some() {
                        this.focus_pending(false, window, cx);
                    } else {
                        window.focus_next(cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::input::FocusPrevious, window, cx| {
                    if this.pending_action.is_some() {
                        this.focus_pending(true, window, cx);
                    } else {
                        window.focus_prev(cx);
                    }
                }),
            )
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::connect))
            .on_action(cx.listener(|this, _: &Save, window, cx| {
                if this.pending_action.is_some() {
                    this.confirm_pending(true, window, cx);
                } else if this.can_save_profile(cx) {
                    this.save(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::Quit, window, cx| {
                cx.stop_propagation();
                this.request_action(crate::PendingAction::Quit, window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::CancelName, window, cx| {
                if this.pending_action.is_some() {
                    this.cancel_pending(window, cx);
                } else if this.name_edit.is_some() {
                    this.cancel_name(window, cx);
                } else {
                    this.context_profile = None;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &NetworkTab, window, cx| {
                this.select_tab(SettingsTab::Network, window, cx)
            }))
            .on_action(cx.listener(|this, _: &DesktopTab, window, cx| {
                this.select_tab(SettingsTab::Desktop, window, cx)
            }))
            .on_action(cx.listener(|this, _: &CredentialsTab, window, cx| {
                this.select_tab(SettingsTab::Credentials, window, cx)
            }))
            .on_action(cx.listener(|this, _: &LauncherTab, window, cx| {
                this.select_tab(SettingsTab::Launcher, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| {
                this.select_tab(this.active_tab.cycle(false), window, cx)
            }))
            .on_action(cx.listener(|this, _: &PreviousTab, window, cx| {
                this.select_tab(this.active_tab.cycle(true), window, cx)
            }))
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px_8()
                            .pt_8()
                            .pb_6()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .text_size(px(22.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(if review.is_some() { "Review import" } else { self.active_tab.title() }),
                            )
                            .child(
                                div()
                                    .mt_2()
                                    .text_color(rgb(colors.muted))
                                    .child(if review.is_some() { "Check the destination and changes. Importing saves a profile without connecting." } else { self.active_tab.description() }),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .relative()
                            .child(
                                div()
                                    .id(("settings-page", self.active_tab as usize))
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(page_scroll)
                                    .px_8()
                                    .pb_6()
                                    .child(page),
                            )
                            .child(Self::scrollbar(page_scroll, cx)),
                    ),
            )
            .when(self.pending_action.is_some(), |root| {
                root.child(self.pending_dialog(cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_sizes_keep_saved_values_in_their_own_row_once() {
        use DesktopSize::{Percent, Pixels};
        for saved in [
            Percent(85),
            Percent(100),
            Pixels(1366, 768),
            Pixels(1920, 1080),
        ] {
            let (percentages, resolutions) = desktop_sizes(saved);
            assert!(percentages.iter().all(|size| matches!(size, Percent(_))));
            assert!(resolutions.iter().all(|size| matches!(size, Pixels(_, _))));
            assert_eq!(
                percentages
                    .into_iter()
                    .chain(resolutions)
                    .filter(|size| *size == saved)
                    .count(),
                1
            );
        }
    }

    #[test]
    fn tab_cycle_follows_sidebar_in_both_directions() {
        use SettingsTab::*;
        assert!(Network.cycle(false) == Credentials);
        assert!(Credentials.cycle(false) == Desktop);
        assert!(Desktop.cycle(false) == Launcher);
        assert!(Launcher.cycle(false) == Network);
        for tab in SettingsTab::ORDER {
            assert!(tab.cycle(false).cycle(true) == tab);
        }
    }

    #[test]
    fn scrollbar_thumb_only_appears_for_overflow_and_stays_on_track() {
        assert_eq!(thumb_geometry(px(600.), px(0.), px(0.)), None);
        assert_eq!(
            thumb_geometry(px(600.), px(200.), px(0.)),
            Some((px(0.), px(450.)))
        );
        assert_eq!(
            thumb_geometry(px(600.), px(200.), px(100.)),
            Some((px(75.), px(450.)))
        );
        assert_eq!(
            thumb_geometry(px(600.), px(200.), px(250.)),
            Some((px(150.), px(450.)))
        );
        assert_eq!(
            thumb_geometry(px(600.), px(18000.), px(18000.)),
            Some((px(576.), px(24.)))
        );
    }
}
