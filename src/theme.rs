//! Shared colors for launcher views and custom-painted GPUI elements.
use gpui::WindowAppearance;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    System,
    #[default]
    Dark,
    Light,
}

pub struct Palette {
    pub bg: u32,
    pub panel: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub disabled_bg: u32,
    pub disabled_text: u32,
    pub accent: u32,
    pub focus: u32,
    pub selected: u32,
    pub active_row: u32,
    pub hover: u32,
    pub error: u32,
    pub connect: u32,
    pub disconnect: u32,
    pub scrollbar: u32,
    pub input_border: u32,
    pub placeholder: u32,
    pub cursor: u32,
    pub selection_rgba: u32,
}

const DARK: Palette = Palette {
    bg: 0x181a1f,
    panel: 0x202329,
    border: 0x30343d,
    text: 0xdce0e5,
    muted: 0x929aa7,
    disabled_bg: 0x333333,
    disabled_text: 0x9c9c9c,
    accent: 0x91bfff,
    focus: 0x293b55,
    selected: 0x263e60,
    active_row: 0x293c56,
    hover: 0x2a2e35,
    error: 0xeda5a5,
    connect: 0x91bfff,
    disconnect: 0x75434a,
    scrollbar: 0x606975,
    input_border: 0x3b414b,
    placeholder: 0x8492a6,
    cursor: 0xe6edf3,
    selection_rgba: 0x608ac060,
};

const LIGHT: Palette = Palette {
    bg: 0xf4f6f8,
    panel: 0xffffff,
    border: 0xd5dce2,
    text: 0x202931,
    muted: 0x53616e,
    disabled_bg: 0xe2e2e2,
    disabled_text: 0x646464,
    accent: 0x1853a6,
    focus: 0xe4efff,
    selected: 0xdbeaff,
    active_row: 0xe1edff,
    hover: 0xedf2f5,
    error: 0xa12e3b,
    connect: 0x205bb3,
    disconnect: 0xf8d8dc,
    scrollbar: 0x818e99,
    input_border: 0xb4bfc9,
    placeholder: 0x606e7b,
    cursor: 0x202931,
    selection_rgba: 0x4686cb48,
};

pub fn palette(cx: &gpui::App) -> &'static Palette {
    let theme = cx.global::<crate::launcher::Settings>().theme;
    if theme.is_dark(cx.window_appearance()) {
        &DARK
    } else {
        &LIGHT
    }
}

impl Theme {
    pub(crate) fn is_dark(self, appearance: WindowAppearance) -> bool {
        match self {
            Self::System => matches!(
                appearance,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
            Self::Dark => true,
            Self::Light => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_system_theme_tracks_desktop_appearance() {
        use WindowAppearance::*;
        for appearance in [Light, VibrantLight, Dark, VibrantDark] {
            assert_eq!(
                Theme::System.is_dark(appearance),
                matches!(appearance, Dark | VibrantDark)
            );
            assert!(Theme::Dark.is_dark(appearance));
            assert!(!Theme::Light.is_dark(appearance));
        }
    }

    fn luminance(rgb: u32) -> f64 {
        let channel = |shift: u32| {
            let value = f64::from((rgb >> shift) & 255) / 255.;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    #[test]
    fn both_themes_keep_small_text_readable() {
        for c in [&LIGHT, &DARK] {
            for (fg, bg) in [
                (c.text, c.bg),
                (c.text, c.panel),
                (c.muted, c.panel),
                (c.disabled_text, c.disabled_bg),
                (c.muted, c.bg),
                (c.placeholder, c.bg),
                (c.error, c.panel),
                (c.error, c.bg),
                (c.accent, c.selected),
                (c.accent, c.focus),
                (c.text, c.active_row),
                (c.bg, c.connect),
                (c.text, c.disconnect),
                (c.bg, c.accent),
                (c.text, c.focus),
            ] {
                let (a, b) = (luminance(fg), luminance(bg));
                let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(ratio >= 4.5, "{fg:06x} on {bg:06x} has contrast {ratio}");
            }
        }
    }
}
