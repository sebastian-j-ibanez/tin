//! Desktop preferences shared by the profile, importer and launcher.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DesktopSize {
    Percent(u8),
    Pixels(u16, u16),
}

impl DesktopSize {
    pub fn valid(self) -> bool {
        matches!(
            self,
            Self::Percent(1..=100) | Self::Pixels(200..=8192, 200..=8192)
        )
    }
}

impl std::fmt::Display for DesktopSize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Percent(n) => write!(f, "{n}%"),
            Self::Pixels(w, h) => write!(f, "{w}x{h}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Audio {
    Local = 0,
    Remote = 1,
    Off = 2,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    #[default]
    Off,
    ToRemote,
    ToLocal,
    Both,
}

impl Direction {
    fn destination(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::ToRemote => "remote",
            Self::ToLocal => "local",
            Self::Both => "all",
        }
    }

    pub fn permits(self, files: Self) -> bool {
        files == Self::Off || self == Self::Both || self == files
    }

    fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

// Legacy profiles used a boolean. Keep writing false for older readers
// when disabled. Explicit true restores data sharing but never enables files.
fn read_clipboard<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Direction, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Setting {
        Legacy(bool),
        Current(Direction),
    }
    Ok(match Setting::deserialize(d)? {
        Setting::Legacy(false) => Direction::Off,
        Setting::Legacy(true) => Direction::Both,
        Setting::Current(direction) => direction,
    })
}

fn write_clipboard<S: serde::Serializer>(value: &Direction, s: S) -> Result<S::Ok, S::Error> {
    if value.is_off() {
        s.serialize_bool(false)
    } else {
        value.serialize(s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Desktop {
    pub dynamic: bool,
    pub size: DesktopSize,
    pub scale: Option<u16>,
    pub audio: Audio,
    #[serde(
        deserialize_with = "read_clipboard",
        serialize_with = "write_clipboard"
    )]
    pub clipboard: Direction,
    #[serde(skip_serializing_if = "Direction::is_off")]
    pub clipboard_files: Direction,
    // Read once at startup for profiles written before global launcher settings.
    #[serde(rename = "system_font", skip_serializing)]
    pub legacy_system_font: bool,
}

impl Default for Desktop {
    fn default() -> Self {
        Self {
            dynamic: true,
            size: DesktopSize::Percent(100),
            scale: None,
            audio: Audio::Local,
            clipboard: Direction::Off,
            clipboard_files: Direction::Off,
            legacy_system_font: false,
        }
    }
}

impl Desktop {
    pub fn set_clipboard(&mut self, direction: Direction) {
        self.clipboard = direction;
        if !direction.permits(self.clipboard_files) {
            self.clipboard_files = Direction::Off;
        }
    }

    pub fn validate(self) -> Result<(), String> {
        if !self.clipboard.permits(self.clipboard_files) {
            return Err("File transfers must follow an enabled clipboard direction".into());
        }
        if !self.size.valid() || !matches!(self.scale, None | Some(100..=500)) {
            return Err("Invalid desktop size or scaling".into());
        }
        Ok(())
    }

    pub fn append_options(self, options: &mut Vec<String>) {
        options.push(if self.clipboard == Direction::Off {
            "-clipboard".into()
        } else {
            format!(
                "/clipboard:direction-to:{},files-to:{}",
                self.clipboard.destination(),
                self.clipboard_files.destination()
            )
        });
        options.push(
            if self.dynamic {
                "+dynamic-resolution"
            } else {
                "-dynamic-resolution"
            }
            .into(),
        );
        options.push(format!("/size:{}", self.size));
        if let Some(scale) = self.scale {
            options.push(format!("/scale-desktop:{scale}"));
        }
        options.push(format!("/audio-mode:{}", self.audio as u8));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_clipboard_does_not_grant_file_access() {
        use Direction::*;
        for (json, expected) in [
            (r#"{}"#, Off),
            (r#"{"clipboard":true}"#, Both),
            (r#"{"clipboard":false}"#, Off),
        ] {
            let d: Desktop = serde_json::from_str(json).unwrap();
            assert_eq!((d.clipboard, d.clipboard_files), (expected, Off));
        }
        let mut d = Desktop {
            clipboard: Both,
            clipboard_files: Both,
            ..Desktop::default()
        };
        d.set_clipboard(ToRemote);
        assert_eq!(d.clipboard_files, Off);
        d.clipboard_files = ToLocal;
        assert!(d.validate().is_err());
        d.set_clipboard(Off);
        assert_eq!(d.clipboard_files, Off);
    }

    #[test]
    fn clipboard_options_are_explicit_and_round_trip() {
        use Direction::*;
        for (data, files, option) in [
            (Off, Off, "-clipboard"),
            (ToRemote, Off, "/clipboard:direction-to:remote,files-to:off"),
            (
                ToLocal,
                ToLocal,
                "/clipboard:direction-to:local,files-to:local",
            ),
            (
                Both,
                ToRemote,
                "/clipboard:direction-to:all,files-to:remote",
            ),
            (Both, Both, "/clipboard:direction-to:all,files-to:all"),
        ] {
            let d = Desktop {
                clipboard: data,
                clipboard_files: files,
                ..Desktop::default()
            };
            let json = serde_json::to_string(&d).unwrap();
            assert_eq!(serde_json::from_str::<Desktop>(&json).unwrap(), d);
            let mut options = vec![];
            d.append_options(&mut options);
            assert_eq!(options[0], option);
        }
    }
}
