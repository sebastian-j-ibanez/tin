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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Desktop {
    pub dynamic: bool,
    pub size: DesktopSize,
    pub scale: Option<u16>,
    pub audio: Audio,
    pub clipboard: bool,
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
            clipboard: true,
            legacy_system_font: false,
        }
    }
}

impl Desktop {
    pub fn validate(self) -> Result<(), String> {
        if !self.size.valid() || !matches!(self.scale, None | Some(100..=500)) {
            return Err("Invalid desktop size or scaling".into());
        }
        Ok(())
    }

    pub fn append_options(self, options: &mut Vec<String>) {
        options.push(
            if self.clipboard {
                "+clipboard"
            } else {
                "-clipboard"
            }
            .into(),
        );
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
