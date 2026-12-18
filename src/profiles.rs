//! Ordered, named connection profiles. Passwords never enter this store.
use crate::connection::{Profile, profile_path};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const HEADER: &str = "tin-profiles-v1";
const EXTENDED_FILE: &str = "profiles-v2.conf";
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedProfile {
    pub id: String,
    pub name: String,
    pub settings: Profile,
    pub same_password: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Store {
    pub entries: Vec<SavedProfile>,
    pub active_id: String,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            entries: vec![SavedProfile {
                id: "default".into(),
                name: "Default".into(),
                settings: Profile::default(),
                same_password: true,
            }],
            active_id: "default".into(),
        }
    }
}

impl Store {
    pub fn load() -> Result<Self, String> {
        let legacy = profile_path()?;
        Self::load_from(&legacy.with_file_name("profiles.conf"), &legacy)
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&profile_path()?.with_file_name("profiles.conf"))
    }

    pub fn get(&self, id: &str) -> Option<&SavedProfile> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut SavedProfile> {
        self.entries.iter_mut().find(|entry| entry.id == id)
    }

    pub fn active(&self) -> &SavedProfile {
        self.get(&self.active_id).expect("validated active profile")
    }

    pub fn set_active(&mut self, id: &str) -> Result<(), String> {
        self.get(id).ok_or("Profile no longer exists")?;
        self.active_id = id.into();
        Ok(())
    }

    /// Move an entry before/after another without changing the active profile.
    /// Returns false for an unchanged order. Call `save` to persist.
    pub fn move_relative(
        &mut self,
        source: &str,
        target: &str,
        after: bool,
    ) -> Result<bool, String> {
        let source_index = self
            .entries
            .iter()
            .position(|entry| entry.id == source)
            .ok_or("Profile no longer exists")?;
        let target_index = self
            .entries
            .iter()
            .position(|entry| entry.id == target)
            .ok_or("Profile no longer exists")?;
        if source == target {
            return Ok(false);
        }
        let insertion =
            target_index + usize::from(after) - usize::from(source_index < target_index);
        if insertion == source_index {
            return Ok(false);
        }
        let entry = self.entries.remove(source_index);
        self.entries.insert(insertion, entry);
        Ok(true)
    }

    /// Insert at the top and select the new entry. Call `save` to persist.
    pub fn create(&mut self, name: &str, settings: &Profile) -> Result<String, String> {
        let name = self.checked_name(name, None)?;
        settings.encode()?;
        let id = loop {
            let sequence = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let id = format!("p-{timestamp:x}-{:x}-{sequence:x}", std::process::id());
            if self.get(&id).is_none() {
                break id;
            }
        };
        self.entries.insert(
            0,
            SavedProfile {
                id: id.clone(),
                name,
                settings: settings.clone(),
                same_password: true,
            },
        );
        self.active_id = id.clone();
        Ok(id)
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), String> {
        let name = self.checked_name(name, Some(id))?;
        self.get_mut(id).ok_or("Profile no longer exists")?.name = name;
        Ok(())
    }

    pub fn duplicate(&mut self, id: &str, name: &str) -> Result<String, String> {
        let source = self.get(id).ok_or("Profile no longer exists")?.clone();
        let new_id = self.create(name, &source.settings)?;
        self.get_mut(&new_id).expect("new profile").same_password = source.same_password;
        Ok(new_id)
    }

    pub fn delete(&mut self, id: &str) -> Result<SavedProfile, String> {
        let index = self
            .entries
            .iter()
            .position(|entry| entry.id == id)
            .ok_or("Profile no longer exists")?;
        if self.entries.len() == 1 {
            return Err("Keep at least one connection profile".into());
        }
        let removed = self.entries.remove(index);
        if self.active_id == id {
            self.active_id = self.entries[0].id.clone();
        }
        Ok(removed)
    }

    fn checked_name(&self, name: &str, except: Option<&str>) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Enter a profile name".into());
        }
        if name.chars().any(char::is_control) {
            return Err("Profile names must not contain control characters".into());
        }
        if self.entries.iter().any(|entry| {
            Some(entry.id.as_str()) != except && entry.name.to_lowercase() == name.to_lowercase()
        }) {
            return Err("A profile with that name already exists".into());
        }
        Ok(name.into())
    }

    fn encode(&self) -> Result<String, String> {
        if self.entries.is_empty() || self.get(&self.active_id).is_none() {
            return Err("Invalid active profile".into());
        }
        let mut result = format!("{HEADER}\nactive={}\n", self.active_id);
        for (index, entry) in self.entries.iter().enumerate() {
            if entry.id.is_empty()
                || !entry
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                || self.entries[..index]
                    .iter()
                    .any(|other| other.id == entry.id)
            {
                return Err("Invalid or duplicate profile identifier".into());
            }
            if self.checked_name(&entry.name, Some(&entry.id))? != entry.name {
                return Err("Invalid profile name".into());
            }
            result.push_str(&format!(
                "{}\t{}\t{}\t{}\n",
                entry.id,
                hex(entry.name.as_bytes()),
                hex(entry.settings.encode()?.as_bytes()),
                if entry.same_password {
                    "same"
                } else {
                    "separate"
                }
            ));
        }
        Ok(result)
    }

    fn decode(text: &str) -> Result<Self, String> {
        let mut lines = text.split_terminator('\n');
        if lines.next() != Some(HEADER) {
            return Err("Unsupported profiles format".into());
        }
        let active_id = lines
            .next()
            .and_then(|line| line.strip_prefix("active="))
            .ok_or("Invalid profiles format")?
            .into();
        let mut entries = Vec::new();
        for line in lines {
            let fields: Vec<_> = line.split('\t').collect();
            if fields.len() != 3 && fields.len() != 4 {
                return Err("Invalid profiles format".into());
            }
            let same_password = match fields.get(3).copied() {
                None | Some("same") => true,
                Some("separate") => false,
                _ => return Err("Invalid profile password option".into()),
            };
            entries.push(SavedProfile {
                id: fields[0].into(),
                name: unhex(fields[1])?,
                settings: Profile::decode(&unhex(fields[2])?)?,
                same_password,
            });
        }
        let store = Self { entries, active_id };
        store.encode()?;
        Ok(store)
    }

    fn load_from(path: &Path, legacy: &Path) -> Result<Self, String> {
        // Only a missing newer file permits a fallback. Never treat corruption
        // or permission errors as permission to use an older connection route.
        match fs::read_to_string(path.with_file_name(EXTENDED_FILE)) {
            Ok(text) => return Self::decode(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(format!("Could not read profiles: {error}")),
        }
        match fs::read_to_string(path) {
            Ok(text) => Self::decode(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let settings = match fs::read_to_string(legacy) {
                    Ok(text) => Profile::decode(&text)?,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => Profile::default(),
                    Err(error) => return Err(format!("Could not read existing settings: {error}")),
                };
                // The stable default ID lets credentials retain their legacy namespace.
                let store = Self {
                    entries: vec![SavedProfile {
                        id: "default".into(),
                        name: "Default".into(),
                        settings,
                        same_password: true,
                    }],
                    active_id: "default".into(),
                };
                store.save_to(path)?;
                Ok(store)
            }
            Err(error) => Err(format!("Could not read profiles: {error}")),
        }
    }

    fn save_to(&self, path: &Path) -> Result<(), String> {
        // The collection format is unchanged, but v0.3.1 rejects the entire
        // collection for one unknown field or comma in a gateway account.
        // Fork once and keep the last compatible collection for rollback.
        let extended = path.with_file_name(EXTENDED_FILE);
        let needs_extended = self.entries.iter().any(|entry| {
            let p = &entry.settings;
            p.gateway_options != crate::gateway::GatewayOptions::default()
                || p.desktop.clipboard != crate::desktop::Direction::Off
                || p.gateway_username.contains(',')
                || p.gateway_domain.contains(',')
        });
        let path = if needs_extended
            || extended
                .try_exists()
                .map_err(|error| format!("Could not check profile storage: {error}"))?
        {
            &extended
        } else {
            path
        };
        write_settings(path, &self.encode()?)
    }
}

pub(crate) fn write_settings(path: &Path, text: &str) -> Result<(), String> {
    let directory = path.parent().ok_or("Invalid settings location")?;
    fs::create_dir_all(directory)
        .map_err(|error| format!("Could not create settings directory: {error}"))?;
    for _ in 0..32 {
        let sequence = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let temporary = directory.join(format!(".settings-{}-{sequence}.tmp", std::process::id()));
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
            Err(error) => return Err(format!("Could not create settings file: {error}")),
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
        return result.map_err(|error| format!("Could not save settings: {error}"));
    }
    Err("Could not allocate a temporary settings file".into())
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    bytes
        .iter()
        .flat_map(|byte| {
            [
                DIGITS[(byte >> 4) as usize] as char,
                DIGITS[(byte & 15) as usize] as char,
            ]
        })
        .collect()
}

fn unhex(value: &str) -> Result<String, String> {
    if !value.len().is_multiple_of(2) {
        return Err("Invalid profiles encoding".into());
    }
    let digit = |b: u8| match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        _ => Err("Invalid profiles encoding".to_string()),
    };
    let bytes: Result<Vec<_>, String> = value
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| Ok(digit(pair[0])? * 16 + digit(pair[1])?))
        .collect();
    String::from_utf8(bytes?).map_err(|_| "Invalid profiles text".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store {
            entries: vec![SavedProfile {
                id: "default".into(),
                name: "Default".into(),
                settings: Profile::default(),
                same_password: true,
            }],
            active_id: "default".into(),
        }
    }

    #[test]
    fn names_order_identity_and_operations() {
        let mut store = store();
        let id = store.create("  Work ☃  ", &Profile::default()).unwrap();
        assert_eq!(store.active().name, "Work ☃");
        assert_eq!(store.entries[0].id, id);
        assert!(store.create("WORK ☃", &Profile::default()).is_err());
        assert!(store.create(" ", &Profile::default()).is_err());
        assert!(store.create("a\nb", &Profile::default()).is_err());
        store.rename(&id, "Office").unwrap();
        assert_eq!(store.active_id, id);
        store.get_mut(&id).unwrap().same_password = false;
        let copy = store.duplicate(&id, "Office copy").unwrap();
        assert!(!store.get(&copy).unwrap().same_password);
        assert_ne!(id, copy);
        assert_eq!(store.entries[0].id, copy);
        store.delete(&copy).unwrap();
        assert_eq!(store.active_id, id);
        store.delete("default").unwrap();
        assert!(store.delete(&id).is_err());
        assert!(store.set_active("missing").is_err());
    }

    #[test]
    fn reorder_preserves_selection_settings_and_round_trips() {
        let mut store = store();
        let a = store.create("A", &Profile::default()).unwrap();
        let b = store
            .create(
                "B",
                &Profile {
                    server: "saved-host".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        let c = store.create("C", &Profile::default()).unwrap();
        let original_b = store.get(&b).unwrap().clone();
        // [C, B, A, Default] -> [B, A, Default, C]
        assert!(store.move_relative(&c, "default", true).unwrap());
        assert_eq!(
            store
                .entries
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            [&b, &a, "default", &c]
        );
        assert_eq!(store.active_id, c);
        assert!(store.move_relative(&c, &b, false).unwrap());
        assert_eq!(store.entries[0].id, c);
        assert_eq!(store.get(&b).unwrap(), &original_b);
        assert!(!store.move_relative(&c, &c, true).unwrap());
        assert!(!store.move_relative(&b, &c, true).unwrap());
        let unchanged = store.clone();
        assert!(store.move_relative("missing", &a, false).is_err());
        assert!(store.move_relative(&a, "missing", true).is_err());
        assert_eq!(store, unchanged);
        assert_eq!(Store::decode(&store.encode().unwrap()).unwrap(), store);
    }

    #[test]
    fn round_trip_and_reject_corrupt_store() {
        let mut store = store();
        let settings = Profile {
            username: " space=\\ü ".into(),
            ..Default::default()
        };
        let id = store.create("Work = ☃", &settings).unwrap();
        store.get_mut(&id).unwrap().same_password = false;
        assert_eq!(Store::decode(&store.encode().unwrap()).unwrap(), store);
        for text in [
            "",
            "tin-profiles-v2\n",
            "tin-profiles-v1\nactive=default\n",
            "tin-profiles-v1\nactive=x\nx\tff\t00\n",
        ] {
            assert!(Store::decode(text).is_err());
        }
        let mut invalid = store.clone();
        invalid.entries[0].id = "bad\nid".into();
        assert!(invalid.encode().is_err());
        invalid = store.clone();
        invalid.entries[0].id = "default".into();
        assert!(invalid.encode().is_err());
        invalid = store;
        invalid.entries[0].name = "default".into();
        assert!(invalid.encode().is_err());
    }

    #[test]
    fn password_option_compatibility_and_validation() {
        let legacy = format!(
            "{HEADER}\nactive=default\ndefault\t{}\t{}\n",
            hex(b"Default"),
            hex(Profile::default().encode().unwrap().as_bytes())
        );
        assert!(Store::decode(&legacy).unwrap().active().same_password);
        let current = store().encode().unwrap();
        assert!(Store::decode(&current.replace("\tsame\n", "\tinvalid\n")).is_err());
        assert!(Store::decode(&current.replace("\tsame\n", "\t\n")).is_err());
        assert!(
            !Store::decode(&current.replace("\tsame\n", "\tseparate\n"))
                .unwrap()
                .active()
                .same_password
        );
    }

    #[test]
    fn gateway_settings_leave_a_readable_rollback_store() {
        let dir = std::env::temp_dir().join(format!(
            "tin-rollback-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("profiles.conf");
        let legacy = dir.join("profile.conf");
        let extended = dir.join(EXTENDED_FILE);
        let mut current = Store::load_from(&path, &legacy).unwrap();
        let original = fs::read_to_string(&path).unwrap();
        let settings = &mut current.entries[0].settings;
        settings.gateway = "gw.example".into();
        settings.gateway_options.transport = crate::gateway::Transport::Http;
        current.save_to(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert_eq!(Store::load_from(&path, &legacy).unwrap(), current);
        let new_id = current.create("Direct", &Profile::default()).unwrap();
        current.save_to(&path).unwrap();
        let mut current = Store::load_from(&path, &legacy).unwrap();
        assert_eq!(current.active_id, new_id);
        assert!(current.active().settings.gateway.is_empty());
        current.set_active("default").unwrap();
        assert_eq!(
            current.active().settings.gateway_options.transport,
            crate::gateway::Transport::Http
        );
        current.get_mut("default").unwrap().settings.gateway_options = Default::default();
        current.save_to(&path).unwrap();
        assert_eq!(Store::load_from(&path, &legacy).unwrap(), current);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        fs::write(&extended, "broken").unwrap();
        assert!(Store::load_from(&path, &legacy).is_err());
        fs::remove_file(&extended).unwrap();
        current.entries[0].settings.desktop.clipboard = crate::desktop::Direction::ToRemote;
        current.save_to(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert_eq!(Store::load_from(&path, &legacy).unwrap(), current);
        fs::remove_file(&extended).unwrap();
        current.entries[0].settings.desktop.clipboard = crate::desktop::Direction::Off;
        current.entries[0].settings.gateway_username = "Surname, First".into();
        current.save_to(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert_eq!(Store::load_from(&path, &legacy).unwrap(), current);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn migration_and_atomic_private_persistence() {
        let sequence = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!(
            "tin-profiles-test-{}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&directory).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(directory.clone());
        let legacy = directory.join("profile.conf");
        let path = directory.join("profiles.conf");
        let original = Profile {
            server: "old-host".into(),
            ..Default::default()
        };
        fs::write(&legacy, original.encode().unwrap()).unwrap();
        let mut migrated = Store::load_from(&path, &legacy).unwrap();
        assert_eq!(migrated.active().id, "default");
        assert_eq!(migrated.active().settings, original);
        migrated.create("New", &Profile::default()).unwrap();
        migrated.save_to(&path).unwrap();
        fs::write(&legacy, "invalid legacy is ignored once migrated").unwrap();
        assert_eq!(Store::load_from(&path, &legacy).unwrap(), migrated);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
        fs::write(&path, "broken").unwrap();
        assert!(Store::load_from(&path, &legacy).is_err());
    }
}
