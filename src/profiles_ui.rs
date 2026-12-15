//! Profile navigation, inline naming, and the unsaved changes prompt.
use gpui::{Context, ElementId, FontWeight, MouseButton, Window, div, prelude::*, px, rgb, rgba};

use crate::{NameEditKind, PendingAction, Tin, launcher::active_font, theme::palette, ui};

const PLUS: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg>"#;
const IMPORT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3v12m-4-4 4 4 4-4M5 16v4h14v-4"/></svg>"#;
const MORE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><circle cx="5" cy="12" r="1.5"/><circle cx="12" cy="12" r="1.5"/><circle cx="19" cy="12" r="1.5"/></svg>"#;

#[derive(Clone)]
pub(crate) struct ProfileDrag {
    id: String,
    name: String,
}

impl Render for ProfileDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = palette(cx);
        div()
            .w(px(172.))
            .px_3()
            .py_2()
            .rounded_md()
            .shadow_md()
            .bg(rgb(colors.panel))
            .border_1()
            .border_color(rgb(colors.accent))
            .font_family(active_font(cx))
            .text_size(px(12.))
            .text_color(rgb(colors.text))
            .overflow_hidden()
            .text_ellipsis()
            .child(self.name.clone())
    }
}

fn drop_zone(id: String, after: bool, cx: &mut Context<Tin>) -> impl IntoElement {
    let colors = palette(cx);
    div()
        .id((
            ElementId::from(if after {
                "profile-drop-after"
            } else {
                "profile-drop-before"
            }),
            id.clone(),
        ))
        .absolute()
        .left_0()
        .right_0()
        .h(gpui::relative(0.5))
        .when(after, |el| el.bottom_0())
        .when(!after, |el| el.top_0())
        .drag_over::<ProfileDrag>(move |style, _, _, _| {
            if after {
                style.border_b_2().border_color(rgb(colors.accent))
            } else {
                style.border_t_2().border_color(rgb(colors.accent))
            }
        })
        .on_drop(cx.listener(move |this, drag: &ProfileDrag, _, cx| {
            cx.stop_propagation();
            this.reorder_profiles(&drag.id, &id, after, cx);
        }))
}

struct Hint(gpui::SharedString);
impl Render for Hint {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = palette(cx);
        div()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(colors.border))
            .bg(rgb(colors.bg))
            .text_color(rgb(colors.text))
            .text_size(px(11.))
            .font_family(active_font(cx))
            .child(self.0.clone())
    }
}

fn control(
    id: impl Into<ElementId>,
    cx: &mut Context<Tin>,
    activate: impl Fn(&mut Tin, &mut Window, &mut Context<Tin>) + Clone + 'static,
) -> gpui::Stateful<gpui::Div> {
    let colors = palette(cx);
    let click = activate.clone();
    div()
        .id(id)
        .key_context("Button")
        .tab_index(0)
        .cursor_pointer()
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |style| style.border_color(rgb(colors.accent)))
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            click(this, window, cx);
        }))
        .on_action(cx.listener(move |this, _: &ui::Activate, window, cx| {
            cx.stop_propagation();
            activate(this, window, cx);
        }))
}

impl Tin {
    fn profile_name_editor(&self, cx: &mut Context<Self>) -> gpui::Div {
        let colors = palette(cx);
        let error = self
            .name_edit
            .as_ref()
            .map(|edit| edit.error.as_str())
            .unwrap_or_default();
        div()
            .key_context("ProfileName")
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.cancel_name(window, cx);
            }))
            .flex()
            .flex_col()
            .gap_2()
            .py_1()
            .on_action(cx.listener(|this, _: &crate::ConfirmName, window, cx| {
                cx.stop_propagation();
                this.commit_name(window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::CancelName, window, cx| {
                cx.stop_propagation();
                this.cancel_name(window, cx);
            }))
            .child(self.name_input.clone())
            .when(!error.is_empty(), |element| {
                element.child(
                    div()
                        .text_size(px(10.))
                        .line_height(px(15.))
                        .text_color(rgb(colors.error))
                        .child(error.to_string()),
                )
            })
    }

    pub(crate) fn profiles_sidebar(&self, cx: &mut Context<Self>) -> gpui::Div {
        let colors = palette(cx);
        let dirty = self.dirty(cx);
        let mut list = div().flex().flex_col().gap_1();
        if self.naming_new_profile() {
            list = list.child(self.profile_name_editor(cx));
        }
        for profile in &self.store.entries {
            if self.name_edit.as_ref().is_some_and(
                |edit| matches!(&edit.kind, NameEditKind::Rename { id } if id == &profile.id),
            ) {
                list = list.child(self.profile_name_editor(cx));
                continue;
            }
            let menu_highlight = rgba((colors.text << 8) | 0x18);
            let menu_open = self.context_profile.as_ref() == Some(&profile.id);
            let selected = profile.id == self.store.active_id;
            let id = profile.id.clone();
            let context_id = id.clone();
            let more_id = id.clone();
            let tooltip_name = profile.name.clone();
            let mut row = div().flex().flex_col().gap_1().child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .when(selected, |row| row.bg(rgb(colors.active_row)))
                    .when(!selected && menu_open, |row| row.bg(rgb(colors.hover)))
                    .when(!selected && !menu_open, |row| {
                        row.hover(move |style| style.bg(rgb(colors.hover)))
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_context(context_id.clone(), cx);
                        }),
                    )
                    .child(
                        control(
                            (ElementId::from("profile"), profile.id.clone()),
                            cx,
                            move |this, window, cx| {
                                if this.context_profile.take().is_some() {
                                    cx.notify();
                                }
                                this.request_action(PendingAction::Switch(id.clone()), window, cx);
                            },
                        )
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_1()
                        .min_w_0()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .text_color(rgb(if selected || menu_open {
                            colors.text
                        } else {
                            colors.muted
                        }))
                        .hover(move |style| style.text_color(rgb(colors.text)))
                        .when(self.can_reorder_profiles(), |name| {
                            name.on_drag(
                                ProfileDrag {
                                    id: profile.id.clone(),
                                    name: profile.name.clone(),
                                },
                                |drag, _, _, cx| cx.new(|_| drag.clone()),
                            )
                        })
                        .tooltip(move |_, cx| cx.new(|_| Hint(tooltip_name.clone().into())).into())
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(profile.name.clone()),
                        )
                        .when(selected && dirty, |element| {
                            element.child(
                                div()
                                    .size(px(5.))
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(rgb(colors.accent)),
                            )
                        }),
                    )
                    .child(
                        control(
                            (ElementId::from("profile-menu"), profile.id.clone()),
                            cx,
                            move |this, _, cx| {
                                this.toggle_context(more_id.clone(), cx);
                            },
                        )
                        .mr_1()
                        .p_1()
                        .rounded_sm()
                        .when(menu_open, |button| button.bg(menu_highlight))
                        .hover(move |style| style.bg(menu_highlight))
                        .tooltip(move |_, cx| cx.new(|_| Hint("Profile actions".into())).into())
                        .child(
                            ui::icon(colors, MORE)
                                .size(px(16.))
                                .when(menu_open, |icon| icon.text_color(rgb(colors.accent))),
                        ),
                    )
                    .when(self.can_reorder_profiles(), |row| {
                        row.child(drop_zone(profile.id.clone(), false, cx))
                            .child(drop_zone(profile.id.clone(), true, cx))
                    }),
            );
            if menu_open {
                let rename_id = profile.id.clone();
                let duplicate_id = profile.id.clone();
                let delete_id = profile.id.clone();
                // The menu inset plus each item's padding matches the profile's px_3.
                let menu_item = |item: gpui::Stateful<gpui::Div>| {
                    item.flex()
                        .items_center()
                        .p_2()
                        .rounded_sm()
                        .hover(move |style| style.bg(rgb(colors.hover)))
                };
                // Dismiss on release so collapsing the inline menu cannot
                // move the next row out from under a pending click.
                row = row
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.context_profile = None;
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .p_1()
                            .gap_1()
                            .rounded_md()
                            .bg(rgb(colors.bg))
                            .child(
                                menu_item(control(
                                    (ElementId::from("rename-profile"), profile.id.clone()),
                                    cx,
                                    move |this, window, cx| {
                                        this.begin_rename(rename_id.clone(), window, cx);
                                    },
                                ))
                                .child("Rename"),
                            )
                            .child(
                                menu_item(control(
                                    (ElementId::from("duplicate-profile"), profile.id.clone()),
                                    cx,
                                    move |this, window, cx| {
                                        this.request_action(
                                            PendingAction::Duplicate(duplicate_id.clone()),
                                            window,
                                            cx,
                                        );
                                    },
                                ))
                                .child("Duplicate"),
                            )
                            .child(
                                menu_item(control(
                                    (ElementId::from("delete-profile"), profile.id.clone()),
                                    cx,
                                    move |this, window, cx| {
                                        this.request_action(
                                            PendingAction::Delete(delete_id.clone()),
                                            window,
                                            cx,
                                        );
                                    },
                                ))
                                .text_color(rgb(colors.error))
                                .child("Delete"),
                            ),
                    );
            }
            list = list.child(row);
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .mb_6()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl_3()
                    .pb_1()
                    .child(
                        div()
                            .text_size(px(17.))
                            .line_height(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Profiles"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                ui::button("import-profile", cx, |this, window, cx| {
                                    this.request_action(PendingAction::Import, window, cx)
                                })
                                .p_1()
                                .rounded_md()
                                .hover(move |style| style.bg(rgb(colors.border)))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| Hint("Import RDP file…".into())).into()
                                })
                                .child(ui::icon(colors, IMPORT)),
                            )
                            .child(
                                ui::button("new-profile", cx, |this, window, cx| {
                                    this.request_action(PendingAction::New, window, cx)
                                })
                                .p_1()
                                .rounded_md()
                                .hover(move |style| style.bg(rgb(colors.border)))
                                .tooltip(move |_, cx| cx.new(|_| Hint("New profile".into())).into())
                                .child(ui::icon(colors, PLUS)),
                            ),
                    ),
            )
            .child(list)
    }

    pub(crate) fn pending_dialog(&self, cx: &mut Context<Self>) -> gpui::Div {
        let colors = palette(cx);
        let content = match &self.pending_action {
            Some(PendingAction::ConfirmDelete(id)) => {
                let Some(profile) = self.store.get(id) else {
                    return div();
                };
                self.delete_dialog(&profile.name, cx)
            }
            _ => self.unsaved_dialog(cx),
        };
        div()
            .absolute()
            .occlude()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000099))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w(px(if self.confirming_delete() { 340. } else { 460. }))
                    .p_6()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(colors.border))
                    .bg(rgb(colors.panel))
                    .flex()
                    .flex_col()
                    .child(content),
            )
    }

    fn delete_dialog(&self, name: &str, cx: &mut Context<Self>) -> gpui::Div {
        let colors = palette(cx);
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .id("delete-question")
                    .w_full()
                    .max_h(px(300.))
                    .overflow_y_scroll()
                    .whitespace_normal()
                    .text_center()
                    .text_size(px(18.))
                    .line_height(px(26.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Delete Profile '{name}'?")),
            )
            .child(
                div()
                    .flex()
                    .justify_center()
                    .gap_2()
                    .child(
                        ui::button("delete-profile-confirm", cx, Self::confirm_delete)
                            .track_focus(&self.pending_focus[1])
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .focus(|style| style.border_color(rgb(colors.text)))
                            .bg(rgb(colors.disconnect))
                            .text_color(rgb(colors.text))
                            .hover(|style| style.opacity(0.85))
                            .child("Delete"),
                    )
                    .child(
                        ui::button("delete-profile-cancel", cx, Self::cancel_pending)
                            .track_focus(&self.pending_focus[0])
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(colors.border))
                            .hover(move |style| style.bg(rgb(colors.hover)))
                            .child("Cancel"),
                    ),
            )
    }

    fn unsaved_dialog(&self, cx: &mut Context<Self>) -> gpui::Div {
        let colors = palette(cx);
        let busy = self.dialog_busy || self.credentials_busy();
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Unsaved changes"),
            )
            .child(format!(
                "Save changes to {} before continuing?",
                self.store.active().name
            ))
            .when(self.is_error, |element| {
                element.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(colors.error))
                        .child(self.status.clone()),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        ui::button("cancel-pending", cx, |this, window, cx| {
                            this.cancel_pending(window, cx)
                        })
                        .track_focus(&self.pending_focus[0])
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(colors.border))
                        .child("Cancel"),
                    )
                    .child(
                        ui::button("discard-pending", cx, |this, window, cx| {
                            this.confirm_pending(false, window, cx)
                        })
                        .track_focus(&self.pending_focus[1])
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(colors.border))
                        .child("Discard"),
                    )
                    .child(
                        ui::button("save-pending", cx, |this, window, cx| {
                            this.confirm_pending(true, window, cx)
                        })
                        .track_focus(&self.pending_focus[2])
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .focus(|style| style.border_color(rgb(colors.text)))
                        .bg(rgb(if busy { colors.border } else { colors.accent }))
                        .text_color(rgb(if busy { colors.text } else { colors.bg }))
                        .child(if busy { "Saving…" } else { "Save" }),
                    ),
            )
    }
}
