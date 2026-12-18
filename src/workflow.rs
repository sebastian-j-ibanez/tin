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

enum KeyringChange {
    Keep,
    Write(Vec<u8>),
    Remove,
}

impl Snapshot {
    // Compute everything from a copy. Failed validation or persistence must
    // never switch the live form to sharing the remote password.
    fn prepare_save(
        &mut self,
        loaded_identity: Option<&str>,
        previous: Option<&Snapshot>,
    ) -> Result<KeyringChange, String> {
        if credentials::binding_changed(loaded_identity, &self.settings) {
            return Err("Enter passwords for the new connection details.".into());
        }
        if self.remember_password {
            self.settings.validate()?;
        } else {
            self.settings.validate_gateway_draft()?;
        }
        if self.settings.gateway.is_empty() {
            self.same_password = true;
            self.gateway_password.clear();
        }
        if !self.remember_password {
            // Unchecked is the initial state on failed, skipped, mismatched
            // or missing reads. Only a loaded password can be unchecked to forget it.
            return Ok(if loaded_identity.is_some() {
                KeyringChange::Remove
            } else {
                KeyringChange::Keep
            });
        }
        if loaded_identity.is_some()
            && previous.is_some_and(|saved| {
                saved.remember_password
                    && saved.same_password == self.same_password
                    && saved.password == self.password
                    && saved.gateway_password == self.gateway_password
            })
        {
            return Ok(KeyringChange::Keep);
        }
        credentials::SavedPasswords {
            identity: credentials::identity(&self.settings),
            password: self.password.clone(),
            gateway_password: self.gateway_password.clone(),
            same_password: self.same_password,
        }
        .encode()
        .map(KeyringChange::Write)
    }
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
        self.open_active(false, window, cx);
        if let Some(saved) = saved.filter(|saved| {
            credentials::identity(&saved.settings)
                == credentials::identity(&self.store.active().settings)
        }) {
            self.same_password = saved.same_password;
            self.remember_password = saved.remember_password;
            self.loaded_identity = saved
                .remember_password
                .then(|| credentials::identity(&saved.settings));
            self.password
                .update(cx, |input, cx| input.set_value(saved.password, cx));
            self.gateway_password
                .update(cx, |input, cx| input.set_value(saved.gateway_password, cx));
        }
        self.clean_snapshot = Some(self.snapshot(cx));
        self.select_tab(self.active_tab, window, cx);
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
                self.select_tab(self.active_tab, window, cx);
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
        self.loaded_identity = None;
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
        self.gateway_options = profile.gateway_options;
        self.same_password = self.store.active().same_password;
        self.remember_password = false;
        self.import_warnings.clear();
        self.name_edit = None;
        self.context_profile = None;
        self.status.clear();
        self.is_error = false;
        self.clean_snapshot = Some(self.snapshot(cx));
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
        let mut snapshot = self.snapshot(cx);
        if self.clear_stale_passwords(&snapshot.settings, cx) {
            self.dialog_busy = false;
            return;
        }
        let change = match snapshot.prepare_save(
            self.loaded_identity.as_deref(),
            self.clean_snapshot.as_ref(),
        ) {
            Ok(change) => change,
            Err(error) => {
                self.fail(error, cx);
                return;
            }
        };
        let mut candidate = self.store.clone();
        let id = candidate.active_id.clone();
        let saved = candidate.get_mut(&id).expect("active profile");
        saved.settings = snapshot.settings.clone();
        saved.same_password = snapshot.same_password;
        if let Err(error) = candidate.save() {
            self.fail(error, cx);
            return;
        }
        self.store = candidate;
        let key = credentials::key(&id);
        let task = match change {
            KeyringChange::Keep => {
                self.finish_save(snapshot, false, window, cx);
                return;
            }
            KeyringChange::Write(secrets) => {
                cx.write_credentials(&key, credentials::ACCOUNT, &secrets)
            }
            KeyringChange::Remove => cx.delete_credentials(&key),
        };
        self.keyring = crate::KeyringState::Updating;
        self.status = "Profile saved. Updating the Linux keyring…".into();
        self.is_error = false;
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.keyring = crate::KeyringState::Idle;
                this.dialog_busy = false;
                if this.store.active_id != id {
                    cx.notify();
                    return;
                }
                let removing = !snapshot.remember_password;
                if result.is_ok() {
                    this.finish_save(snapshot, removing, window, cx);
                } else {
                    let error = if removing {
                        "Profile saved, but its remembered password could not be removed from the Linux keyring."
                    } else {
                        "Profile saved, but its password could not be saved to the Linux keyring."
                    };
                    this.fail(error.into(), cx);
                }
            });
        }).detach();
        cx.notify();
    }

    fn finish_save(
        &mut self,
        snapshot: Snapshot,
        removed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.loaded_identity = snapshot
            .remember_password
            .then(|| credentials::identity(&snapshot.settings));
        self.same_password = snapshot.same_password;
        self.clean_snapshot = Some(snapshot);
        self.dialog_busy = false;
        self.status = if removed {
            for input in [&self.password, &self.gateway_password] {
                input.update(cx, |input, cx| input.clear(window, cx));
            }
            "Profile saved. Remembered password removed.".into()
        } else {
            "Profile saved.".into()
        };
        self.is_error = false;
        if let Some(action) = self.pending_action.take() {
            self.run_action(action, window, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{Route, Transport};

    fn remembered() -> Snapshot {
        Snapshot {
            settings: Profile {
                server: "host.invalid".into(),
                username: "remote".into(),
                gateway: "gateway.invalid".into(),
                gateway_username: "gateway-user".into(),
                ..Default::default()
            },
            same_password: false,
            remember_password: true,
            password: "synthetic remote".into(),
            gateway_password: "synthetic gateway".into(),
        }
    }

    #[test]
    fn failed_save_does_not_enable_sharing() {
        let mut form = remembered();
        form.settings.gateway_options.route = Route::DirectFirst;
        form.settings.gateway.clear();
        assert!(form.prepare_save(None, None).is_err());
        assert!(!form.same_password);
        form.settings.gateway = "gateway.invalid".into();
        let KeyringChange::Write(bytes) = form.clone().prepare_save(None, None).unwrap() else {
            panic!("expected a keyring write")
        };
        let saved = credentials::SavedPasswords::decode(&bytes).unwrap();
        assert!(!saved.same_password);
        assert_eq!(saved.gateway_password, form.gateway_password);
    }

    #[test]
    fn stale_credentials_cannot_be_rebound_or_removed() {
        let saved = remembered();
        let id = credentials::identity(&saved.settings);
        for field in 0..5 {
            let mut edited = saved.clone();
            let p = &mut edited.settings;
            [
                &mut p.server,
                &mut p.username,
                &mut p.gateway,
                &mut p.gateway_username,
                &mut p.gateway_domain,
            ][field]
                .push('x');
            assert!(credentials::binding_changed(Some(&id), p));
            assert!(edited.prepare_save(Some(&id), Some(&saved)).is_err());
            edited.remember_password = false;
            assert!(edited.prepare_save(Some(&id), Some(&saved)).is_err());
            assert!(matches!(
                edited.prepare_save(None, Some(&saved)),
                Ok(KeyringChange::Keep)
            ));
        }
    }

    #[test]
    fn only_an_explicit_opt_out_removes_a_loaded_password() {
        let saved = remembered();
        let id = credentials::identity(&saved.settings);
        let mut edited = saved.clone();
        edited.settings.desktop.clipboard = false;
        edited.settings.gateway_options.transport = Transport::Http;
        assert!(!credentials::binding_changed(Some(&id), &edited.settings));
        assert!(matches!(
            edited.prepare_save(Some(&id), Some(&saved)),
            Ok(KeyringChange::Keep)
        ));
        edited.password = "new password".into();
        assert!(matches!(
            edited.prepare_save(Some(&id), Some(&saved)),
            Ok(KeyringChange::Write(_))
        ));
        edited.remember_password = false;
        assert!(matches!(
            edited.prepare_save(Some(&id), Some(&saved)),
            Ok(KeyringChange::Remove)
        ));
    }

    #[test]
    fn unavailable_and_late_reads_preserve_keyring_until_recovery() {
        use credentials::{ACCOUNT, SavedPasswords};
        let mut form = remembered();
        let id = credentials::identity(&form.settings);
        let KeyringChange::Write(bytes) = form.prepare_save(None, None).unwrap() else {
            panic!("expected a keyring write")
        };
        form.remember_password = false;
        form.password.clear();
        form.gateway_password.clear();
        let record = || Ok::<_, ()>(Some((ACCOUNT.to_owned(), bytes.clone())));
        for result in [
            SavedPasswords::from_read(Err(()), &id, true),
            SavedPasswords::from_read(Ok::<_, ()>(None), &id, true),
            SavedPasswords::from_read(record(), &id, false),
            SavedPasswords::from_read(record(), "other", true),
            SavedPasswords::from_read(
                Ok::<_, ()>(Some(("other".into(), bytes.clone()))),
                &id,
                true,
            ),
            SavedPasswords::from_read(Ok::<_, ()>(Some((ACCOUNT.into(), vec![0xff]))), &id, true),
        ] {
            let binding = result.ok().flatten().map(|entry| entry.identity);
            assert!(binding.is_none());
            assert!(matches!(
                form.prepare_save(binding.as_deref(), None),
                Ok(KeyringChange::Keep)
            ));
        }
        let recovered = SavedPasswords::from_read(record(), &id, true)
            .unwrap()
            .unwrap();
        assert_eq!(recovered.identity, id);
        assert_eq!(recovered.gateway_password, remembered().gateway_password);
    }
}
