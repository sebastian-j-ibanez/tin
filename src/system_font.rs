//! Resolve a concrete Linux UI family before rendering. GPUI's .SystemUIFont
//! uses a fixed fallback list on Linux, independent of the desktop preference.
use std::{env, process::Command};

fn output(program: &str, args: &[&str]) -> Option<String> {
    let result = Command::new(program).args(args).output().ok()?;
    if !result.status.success() {
        return None;
    }
    let value = String::from_utf8(result.stdout).ok()?.trim().to_owned();
    (!value.is_empty()).then_some(value)
}

fn kde_family(value: &str) -> &str {
    value.split(',').next().unwrap_or_default().trim()
}

fn gtk_family(value: &str) -> &str {
    let description = value.trim_matches('\'').trim();
    match description.rsplit_once(char::is_whitespace) {
        Some((family, size)) if size.trim_end_matches("px").parse::<f32>().is_ok() => {
            family.trim_end_matches([' ', ','])
        }
        _ => description,
    }
}

fn desktop_family() -> Option<String> {
    let desktop = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if desktop
        .split(':')
        .any(|name| name.eq_ignore_ascii_case("KDE"))
    {
        return ["kreadconfig6", "kreadconfig5"]
            .into_iter()
            .find_map(|cmd| {
                output(
                    cmd,
                    &[
                        "--file",
                        "kdeglobals",
                        "--group",
                        "General",
                        "--key",
                        "font",
                    ],
                )
            })
            .map(|value| kde_family(&value).to_owned());
    }
    if desktop.split(':').any(|name| {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "gnome" | "unity" | "pantheon" | "x-cinnamon"
        )
    }) {
        let schema = if desktop.to_ascii_lowercase().contains("cinnamon") {
            "org.cinnamon.desktop.interface"
        } else {
            "org.gnome.desktop.interface"
        };
        return output("gsettings", &["get", schema, "font-name"])
            .map(|value| gtk_family(&value).to_owned());
    }
    None
}

pub fn resolve(available: &[String]) -> &str {
    let find = |name: &str| {
        available
            .iter()
            .find(|family| family.eq_ignore_ascii_case(name))
            .map(String::as_str)
    };
    desktop_family()
        .as_deref()
        .and_then(find)
        .or_else(|| {
            output("fc-match", &["--format=%{family[0]}", "system-ui"])
                .as_deref()
                .and_then(find)
        })
        .unwrap_or("Noto Sans")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_descriptions_keep_multiword_families() {
        assert_eq!(kde_family("Noto Sans,10,-1,5,400,0,0,0,0,0"), "Noto Sans");
        assert_eq!(gtk_family("'Noto Sans  10'"), "Noto Sans");
        assert_eq!(gtk_family("'Source Sans 3 11.5'"), "Source Sans 3");
        assert_eq!(gtk_family("'DejaVu Sans'"), "DejaVu Sans");
    }
}
