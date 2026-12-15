//! Profile selection, inline naming, import and explicit save transactions.
use crate::{Tin, connection::Profile, credentials, rdp, ui::SettingsTab};
use gpui::{App, Context, Focusable, Window};

#[derive(Clone)]
pub(crate) enum PendingAction {
    Switch(String),
    New,
    Import,
    Duplicate(String),
    Delete(String),
    ConfirmDelete(String),
    Quit,
}

pub(crate) enum NameEditKind {
    New {
        settings: Profile,
        warnings: Vec<String>,
    },
    Rename {
        id: String,
    },
    Duplicate {
        id: String,
    },
}

pub(crate) struct NameEdit {
    pub kind: NameEditKind,
    pub error: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Snapshot {
    settings: Profile,
    same_password: bool,
    remember_password: bool,
    password: String,
    gateway_password: String,
}

impl Tin {
    pub(crate) fn snapshot(&self, cx: &App) -> Snapshot {
        Snapshot {
            settings: self.profile(cx),
            same_password: self.same_password,
            remember_password: self.remember_password,
            // Manually entering a session password doesn't change saved settings.
            password: if self.remember_password {
                self.password.read(cx).value()
            } else {
                String::new()
            },
            gateway_password: if self.remember_password && !self.same_password {
                self.gateway_password.read(cx).value()
            } else {
                String::new()
            },
        }
    }

    pub(crate) fn dirty(&self, cx: &App) -> bool {
        self.clean_snapshot
            .as_ref()
            .is_some_and(|saved| *saved != self.snapshot(cx))
    }

    fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.status = error;
        self.is_error = true;
        self.dialog_busy = false;
        cx.notify();
    }

    pub(crate) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.close_approved {
            return true;
        }
        if self.credentials_busy() || self.dialog_busy {
            return false;
        }
        if self.dirty(cx) {
            self.request_action(PendingAction::Quit, window, cx);
            false
        } else {
            true
        }
    }

    pub(crate) fn request_action(
        &mut self,
        action: PendingAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.credentials_busy() || self.dialog_busy || self.pending_action.is_some() {
            return;
        }
        if matches!(&action, PendingAction::Switch(id) if id == &self.store.active_id) {
            return;
        }
        if !matches!(action, PendingAction::Quit)
            && let Some(error) = self.storage_error.clone()
        {
            self.fail(error, cx);
            return;
        }
        // Leaving inline naming cancels that edit before a save dialog can open.
        self.name_edit = None;
        self.context_profile = None;
        if self.dirty(cx) {
            self.pending_action = Some(action);
            window.focus(&self.pending_focus[2], cx);
            cx.notify();
        } else {
            self.run_action(action, window, cx);
        }
    }

    pub(crate) fn confirm_pending(
        &mut self,
        save: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog_busy || self.credentials_busy() || self.confirming_delete() {
            return;
        }
        if save {
            self.dialog_busy = true;
            self.save(window, cx);
        } else if let Some(action) = self.pending_action.take() {
            self.discard_changes(window, cx);
            self.run_action(action, window, cx);
        }
    }

    fn discard_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.clean_snapshot.clone();
        let active_tab = self.active_tab;
        self.open_active(false, window, cx);
        if let Some(saved) = saved.filter(|saved| {
            credentials::identity(&saved.settings)
                == credentials::identity(&self.store.active().settings)
        }) {
            self.same_password = saved.same_password;
            self.remember_password = saved.remember_password;
            self.password
                .update(cx, |input, cx| input.set_value(saved.password, cx));
            self.gateway_password
                .update(cx, |input, cx| input.set_value(saved.gateway_password, cx));
        }
        self.clean_snapshot = Some(self.snapshot(cx));
        self.select_tab(active_tab, window, cx);
    }

    pub(crate) fn focus_pending(
        &self,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = if self.confirming_delete() { 2 } else { 3 };
        let current = self.pending_focus[..count]
            .iter()
            .position(|handle| handle.is_focused(window))
            .unwrap_or(count - 1);
        let next = (current + if backwards { count - 1 } else { 1 }) % count;
        window.focus(&self.pending_focus[next], cx);
    }

    pub(crate) fn cancel_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_busy || self.credentials_busy() {
            return;
        }
        self.pending_action = None;
        self.select_tab(self.active_tab, window, cx);
    }

    fn run_action(&mut self, action: PendingAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            PendingAction::Switch(id) => {
                let mut store = self.store.clone();
                if let Err(error) = store.set_active(&id).and_then(|_| store.save()) {
                    self.fail(error, cx);
                    return;
                }
                self.store = store;
                self.open_active(true, window, cx);
            }
            PendingAction::New => self.start_name(
                NameEditKind::New {
                    settings: Profile::default(),
                    warnings: vec![],
                },
                String::new(),
                window,
                cx,
            ),
            PendingAction::Import => self.import_file(window, cx),
            PendingAction::Duplicate(id) => {
                let Some(entry) = self.store.get(&id) else {
                    return;
                };
                let name = self.unique_name(&format!("{} copy", entry.name));
                self.start_name(NameEditKind::Duplicate { id }, name, window, cx);
            }
            PendingAction::Delete(id) | PendingAction::ConfirmDelete(id) => {
                if self.store.entries.len() == 1 {
                    self.fail("Keep at least one connection profile".into(), cx);
                    return;
                }
                if self.store.get(&id).is_some() {
                    self.pending_action = Some(PendingAction::ConfirmDelete(id));
                    window.focus(&self.pending_focus[0], cx);
                    cx.notify();
                }
            }
            PendingAction::Quit => {
                self.close_approved = true;
                cx.quit();
            }
        }
    }

    fn unique_name(&self, base: &str) -> String {
        let mut candidate = base.to_string();
        let mut suffix = 2;
        while self
            .store
            .entries
            .iter()
            .any(|e| e.name.to_lowercase() == candidate.to_lowercase())
        {
            candidate = format!("{base} {suffix}");
            suffix += 1;
        }
        candidate
    }

    pub(crate) fn naming_new_profile(&self) -> bool {
        self.name_edit.as_ref().is_some_and(|edit| {
            matches!(
                edit.kind,
                NameEditKind::New { .. } | NameEditKind::Duplicate { .. }
            )
        })
    }

    fn start_name(
        &mut self,
        kind: NameEditKind,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_profile = None;
        self.name_input
            .update(cx, |input, cx| input.set_value(name, cx));
        self.name_edit = Some(NameEdit {
            kind,
            error: String::new(),
        });
        window.focus(&self.name_input.focus_handle(cx), cx);
        cx.notify();
    }

    pub(crate) fn begin_rename(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.credentials_busy() || self.dialog_busy || self.pending_action.is_some() {
            return;
        }
        if let Some(error) = self.storage_error.clone() {
            self.fail(error, cx);
            return;
        }
        let Some(entry) = self.store.get(&id) else {
            return;
        };
        self.start_name(
            NameEditKind::Rename { id: id.clone() },
            entry.name.clone(),
            window,
            cx,
        );
    }

    pub(crate) fn cancel_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let new_profile = self.naming_new_profile();
        self.name_edit = None;
        if new_profile {
            self.select_tab(self.active_tab, window, cx);
        } else {
            self.finish_rename(window, cx);
        }
    }

    fn finish_rename(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.name_input.focus_handle(cx).is_focused(window) {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    pub(crate) fn commit_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.credentials_busy() || self.dialog_busy {
            return;
        }
        let Some(edit) = self.name_edit.take() else {
            return;
        };
        let name = self.name_input.read(cx).value();
        let mut candidate = self.store.clone();
        let mut warnings = vec![];
        let result = match &edit.kind {
            NameEditKind::New {
                settings,
                warnings: imported,
            } => {
                warnings = imported.clone();
                candidate.create(&name, settings).map(|_| ())
            }
            NameEditKind::Rename { id } => candidate.rename(id, &name),
            NameEditKind::Duplicate { id } => candidate.duplicate(id, &name).map(|_| ()),
        }
        .and_then(|_| candidate.save());
        if let Err(error) = result {
            self.name_edit = Some(NameEdit {
                kind: edit.kind,
                error,
            });
            cx.notify();
            return;
        }
        self.store = candidate;
        if matches!(edit.kind, NameEditKind::Rename { .. }) {
            self.finish_rename(window, cx);
            return;
        }
        self.open_active(false, window, cx);
        self.keyring_may_exist = false;
        self.import_warnings = warnings;
        self.status = if self.import_warnings.is_empty() {
            String::new()
        } else {
            format!(
                "Imported profile. {} import notices are listed in Network.",
                self.import_warnings.len()
            )
        };
        self.is_error = false;
        self.select_tab(SettingsTab::Network, window, cx);
    }

    pub(crate) fn can_reorder_profiles(&self) -> bool {
        !self.credentials_busy()
            && !self.dialog_busy
            && self.pending_action.is_none()
            && self.name_edit.is_none()
            && self.storage_error.is_none()
    }

    pub(crate) fn reorder_profiles(
        &mut self,
        source: &str,
        target: &str,
        after: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.can_reorder_profiles() {
            return;
        }
        let mut candidate = self.store.clone();
        match candidate.move_relative(source, target, after) {
            Ok(false) => return,
            Err(error) => {
                self.fail(error, cx);
                return;
            }
            Ok(true) => (),
        }
        if let Err(error) = candidate.save() {
            self.fail(error, cx);
            return;
        }
        // Persist only order: in-progress form edits and credentials stay untouched.
        self.store = candidate;
        self.context_profile = None;
        cx.notify();
    }

    pub(crate) fn toggle_context(&mut self, id: String, cx: &mut Context<Self>) {
        if self.dialog_busy || self.credentials_busy() || self.pending_action.is_some() {
            return;
        }
        self.context_profile = if self.context_profile.as_ref() == Some(&id) {
            None
        } else {
            Some(id)
        };
        cx.notify();
    }

    fn import_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.name_edit = None;
        self.dialog_busy = true;
        self.status.clear();
        let picker = crate::file_picker::pick(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let selection = picker.await;
            let path = match selection {
                Ok(path) => path,
                Err(error) => {
                    let _ = this.update_in(cx, |this, _, cx| this.fail(error, cx));
                    return;
                }
            };
            let Some(path) = path else {
                let _ = this.update_in(cx, |this, _, cx| {
                    this.dialog_busy = false;
                    cx.notify();
                });
                return;
            };
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("rdp"))
            {
                let _ = this.update_in(cx, |this, _, cx| {
                    this.fail("Choose an .rdp file to import".into(), cx)
                });
                return;
            }
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Imported connection")
                .to_string();
            let result = cx
                .background_executor()
                .spawn(async move { rdp::load(&path) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.dialog_busy = false;
                match result {
                    Ok(imported) => {
                        let name = this.unique_name(&name);
                        this.start_name(
                            NameEditKind::New {
                                settings: imported.profile,
                                warnings: imported.warnings,
                            },
                            name,
                            window,
                            cx,
                        );
                    }
                    Err(error) => this.fail(error, cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn open_active(&mut self, load_passwords: bool, window: &mut Window, cx: &mut Context<Self>) {
        let profile = self.store.active().settings.clone();
        if load_passwords {
            self.keyring_may_exist = true;
        }
        for (input, value) in [
            (&self.server, profile.server.clone()),
            (&self.username, profile.username.clone()),
            (&self.gateway, profile.gateway.clone()),
            (&self.gateway_username, profile.gateway_username.clone()),
            (&self.gateway_domain, profile.gateway_domain.clone()),
            (&self.load_balance_info, profile.load_balance_info.clone()),
        ] {
            input.update(cx, |input, cx| input.set_value(value, cx));
        }
        self.password
            .update(cx, |input, cx| input.clear(window, cx));
        self.gateway_password
            .update(cx, |input, cx| input.clear(window, cx));
        self.desktop = profile.desktop;
        self.same_password = self.store.active().same_password;
        self.remember_password = false;
        self.import_warnings.clear();
        self.name_edit = None;
        self.context_profile = None;
        self.status.clear();
        self.is_error = false;
        self.clean_snapshot = Some(self.snapshot(cx));
        self.select_tab(
            if profile.server.is_empty() {
                SettingsTab::Network
            } else {
                SettingsTab::Credentials
            },
            window,
            cx,
        );
        if load_passwords && profile.validate().is_ok() {
            self.load_passwords(credentials::identity(&profile), cx);
        }
    }

    pub(crate) fn confirming_delete(&self) -> bool {
        matches!(self.pending_action, Some(PendingAction::ConfirmDelete(_)))
    }

    pub(crate) fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(PendingAction::ConfirmDelete(id)) = &self.pending_action else {
            return;
        };
        let key = credentials::key(id);
        let mut candidate = self.store.clone();
        let result = candidate.delete(id).and_then(|_| candidate.save());
        self.pending_action = None;
        self.select_tab(self.active_tab, window, cx);
        if let Err(error) = result {
            self.fail(error, cx);
            return;
        }
        let active_changed = candidate.active_id != self.store.active_id;
        self.store = candidate;
        if active_changed {
            self.open_active(false, window, cx);
        }
        self.keyring = crate::KeyringState::Updating;
        let delete = cx.delete_credentials(&key);
        cx.spawn_in(window, async move |this, cx| {
            let result = delete.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.keyring = crate::KeyringState::Idle;
                if active_changed {
                    this.open_active(true, window, cx);
                }
                if result.is_err() {
                    let warning = "Profile deleted, but its remembered password could not be removed from the Linux keyring.".to_string();
                    if this.credentials_busy() {
                        this.deferred_warning = Some(warning);
                    } else {
                        this.fail(warning, cx);
                    }
                } else if !active_changed {
                    this.status = "Profile deleted.".into();
                    this.is_error = false;
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(crate) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.credentials_busy()
            || self.name_edit.is_some()
            || (self.dialog_busy && self.pending_action.is_none())
            || (self.pending_action.is_some() && !self.dialog_busy)
        {
            return;
        }
        if let Some(error) = self.storage_error.clone() {
            self.fail(error, cx);
            return;
        }
        let profile = self.profile(cx);
        if profile.gateway.is_empty() {
            self.same_password = true;
        }
        let remember = self.remember_password;
        let secrets = if remember {
            let saved = credentials::SavedPasswords {
                identity: credentials::identity(&profile),
                password: self.password.read(cx).value(),
                gateway_password: if self.same_password {
                    String::new()
                } else {
                    self.gateway_password.read(cx).value()
                },
                same_password: self.same_password,
            };
            let result = profile.validate().and_then(|_| {
                if !profile.gateway.is_empty()
                    && (if self.same_password {
                        &saved.password
                    } else {
                        &saved.gateway_password
                    })
                    .contains(',')
                {
                    return Err("Gateway passwords containing commas are not supported yet".into());
                }
                saved.encode()
            });
            match result {
                Ok(bytes) => bytes,
                Err(error) => {
                    self.fail(error, cx);
                    return;
                }
            }
        } else {
            vec![]
        };
        let mut candidate = self.store.clone();
        let saved = candidate
            .get_mut(&candidate.active_id.clone())
            .expect("active profile");
        saved.settings = profile;
        saved.same_password = self.same_password;
        if let Err(error) = candidate.save() {
            self.fail(error, cx);
            return;
        }
        self.store = candidate;
        if !remember && !self.keyring_may_exist {
            self.clean_snapshot = Some(self.snapshot(cx));
            self.dialog_busy = false;
            self.status = "Profile saved.".into();
            self.is_error = false;
            if let Some(action) = self.pending_action.take() {
                self.run_action(action, window, cx);
            }
            cx.notify();
            return;
        }
        let id = self.store.active_id.clone();
        let key = credentials::key(&id);
        self.keyring = crate::KeyringState::Updating;
        self.status = "Profile saved. Updating the Linux keyring…".into();
        self.is_error = false;
        let task = if remember {
            cx.write_credentials(&key, credentials::ACCOUNT, &secrets)
        } else {
            cx.delete_credentials(&key)
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.keyring = crate::KeyringState::Idle;
                this.dialog_busy = false;
                if this.store.active_id != id { cx.notify(); return; }
                match result {
                    Ok(()) => {
                        this.keyring_may_exist = remember;
                        this.clean_snapshot = Some(this.snapshot(cx));
                        this.status = if remember { "Profile saved." } else { "Profile saved. Any remembered password was removed." }.into(); this.is_error = false;
                        if let Some(action) = this.pending_action.take() { this.run_action(action, window, cx); }
                    }
                    Err(_) => this.fail(if remember { "Profile saved, but its password could not be saved to the Linux keyring." } else { "Profile saved, but its remembered password could not be removed from the Linux keyring." }.into(), cx),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
