//! Global preferences live alongside profiles and are saved immediately.
use crate::{
    connection::profile_path,
    profiles::{Store, write_settings},
};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LauncherFont {
    System,
    NotoSans,
    #[default]
    #[serde(alias = "martian_mono")]
    Lilex,
}

impl LauncherFont {
    fn from_legacy(system_font: bool) -> Self {
        if system_font {
            Self::System
        } else {
            Self::Lilex
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IconColor {
    #[default]
    System,
    Light,
    Dark,
}

// Older launcher.json files stored a boolean named system_font.
fn read_font<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<LauncherFont, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StoredFont {
        Named(LauncherFont),
        Legacy(bool),
    }
    Ok(match StoredFont::deserialize(deserializer)? {
        StoredFont::Named(font) => font,
        StoredFont::Legacy(system) => LauncherFont::from_legacy(system),
    })
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    #[serde(default, alias = "system_font", deserialize_with = "read_font")]
    pub launcher_font: LauncherFont,
    #[serde(default)]
    pub theme: crate::theme::Theme,
    #[serde(default)]
    pub icon_color: IconColor,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub minimize_to_tray_on_connect: bool,
}

impl gpui::Global for Settings {}

struct ActiveFont(gpui::SharedString);
impl gpui::Global for ActiveFont {}

pub fn active_font(cx: &gpui::App) -> gpui::SharedString {
    cx.global::<ActiveFont>().0.clone()
}

fn path() -> Result<PathBuf, String> {
    Ok(profile_path()?.with_file_name("launcher.json"))
}

impl Settings {
    fn font(self, system: impl FnOnce() -> String) -> String {
        match self.launcher_font {
            LauncherFont::System => system(),
            LauncherFont::NotoSans => "Noto Sans".into(),
            LauncherFont::Lilex => "Lilex".into(),
        }
    }

    pub fn apply(self, cx: &mut gpui::App) {
        let family = self.font(|| {
            let names = cx.text_system().all_font_names();
            crate::system_font::resolve(&names).to_owned()
        });
        cx.set_global(ActiveFont(family.into()));
        cx.set_global(self);
    }

    pub fn load(store: &mut Store) -> (Self, Option<String>) {
        let migrated = Self::take_legacy(store);
        match path().and_then(|path| Self::load_from(&path, migrated)) {
            Ok(settings) => (settings, None),
            Err(error) => (migrated, Some(error)),
        }
    }

    fn take_legacy(store: &mut Store) -> Self {
        let migrated = Self {
            launcher_font: LauncherFont::from_legacy(
                store.active().settings.desktop.legacy_system_font,
            ),
            ..Self::default()
        };
        for entry in &mut store.entries {
            entry.settings.desktop.legacy_system_font = false;
        }
        migrated
    }

    fn load_from(path: &Path, migrated: Self) -> Result<Self, String> {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(|_| {
                "Invalid launcher.json. Launcher preferences could not be loaded.".into()
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if migrated != Self::default() {
                    migrated.save_to(path)?;
                }
                Ok(migrated)
            }
            Err(error) => Err(format!("Could not load launcher settings: {error}")),
        }
    }

    pub fn save(self) -> Result<(), String> {
        self.save_to(&path()?)
    }

    fn save_to(self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&self)
            .map_err(|_| "Could not encode launcher settings")?;
        write_settings(path, &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::Profile;

    #[test]
    fn lilex_is_the_default_and_replaces_martian_mono() {
        assert_eq!(Settings::default().font(|| "Cantarell".into()), "Lilex");
        assert_eq!(
            Settings::take_legacy(&mut Store::default()).font(|| "Cantarell".into()),
            "Lilex"
        );
        let old: Settings =
            serde_json::from_str(r#"{"launcher_font":"martian_mono","theme":"light"}"#).unwrap();
        assert_eq!(old.font(|| "Cantarell".into()), "Lilex");
        assert_eq!(old.theme, crate::theme::Theme::Light);
        assert_eq!(serde_json::to_value(old).unwrap()["launcher_font"], "lilex");
    }

    #[test]
    fn font_choices_round_trip_and_preserve_old_preferences() {
        let legacy: Settings =
            serde_json::from_str(r#"{"system_font":false,"theme":"light"}"#).unwrap();
        assert_eq!(legacy.font(|| "Cantarell".into()), "Lilex");
        assert_eq!(legacy.theme, crate::theme::Theme::Light);
        for (launcher_font, family) in [
            (LauncherFont::System, "Cantarell"),
            (LauncherFont::NotoSans, "Noto Sans"),
            (LauncherFont::Lilex, "Lilex"),
        ] {
            let settings = Settings {
                launcher_font,
                ..legacy
            };
            let text = serde_json::to_string(&settings).unwrap();
            assert!(!text.contains("system_font"));
            let restored: Settings = serde_json::from_str(&text).unwrap();
            assert_eq!(restored, settings);
            assert_eq!(restored.font(|| "Cantarell".into()), family);
        }
    }

    #[test]
    fn old_font_is_taken_from_active_profile_and_dropped_from_profile_encoding() {
        let old =
            Profile::decode("tin-profile-v1\ndesktop={\"system_font\":true,\"clipboard\":false}\n")
                .unwrap();
        assert!(!old.encode().unwrap().contains("system_font"));
        let mut store = Store::default();
        store.create("Work", &old).unwrap();
        let settings = Settings::take_legacy(&mut store);
        assert_eq!(settings.launcher_font, LauncherFont::System);
        assert_eq!(
            store.active().settings.desktop.clipboard,
            crate::desktop::Direction::Off
        );
        assert!(!store.active().settings.desktop.legacy_system_font);
        store.set_active("default").unwrap();
        assert_eq!(settings.launcher_font, LauncherFont::System);
    }

    #[test]
    fn saved_launcher_choice_wins_over_profiles_across_restarts() {
        let dir = std::env::temp_dir().join(format!("tin-launcher-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("launcher.json");
        let system = Settings {
            launcher_font: LauncherFont::System,
            ..Settings::default()
        };
        let mono = Settings::default();
        assert_eq!(Settings::load_from(&file, system).unwrap(), system);
        assert_eq!(Settings::load_from(&file, mono).unwrap(), system);
        fs::write(&file, r#"{"system_font":true}"#).unwrap();
        let mut settings = Settings::load_from(&file, mono).unwrap();
        assert_eq!(settings.theme, crate::theme::Theme::Dark);
        assert_eq!(settings.launcher_font, LauncherFont::System);
        assert_eq!(settings.icon_color, IconColor::System);
        assert!(!settings.minimize_to_tray_on_connect);
        assert!(!Settings::default().minimize_to_tray_on_connect);
        settings.minimize_to_tray_on_connect = true;
        settings.icon_color = IconColor::Dark;
        settings.theme = crate::theme::Theme::Light;
        settings.save_to(&file).unwrap();
        assert_eq!(Settings::load_from(&file, mono).unwrap(), settings);
        settings.icon_color = IconColor::Light;
        settings.theme = crate::theme::Theme::System;
        settings.save_to(&file).unwrap();
        assert_eq!(Settings::load_from(&file, mono).unwrap(), settings);
        mono.save_to(&file).unwrap();
        assert_eq!(Settings::load_from(&file, system).unwrap(), mono);
        fs::write(&file, "broken").unwrap();
        assert!(Settings::load_from(&file, system).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "broken");
        fs::remove_file(file).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
