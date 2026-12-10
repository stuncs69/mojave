use mojave_ui::shortcuts;

pub fn accel_for(chord: &str, preview: bool) -> Option<String> {
    let mut mods = String::new();
    let mut key = None;
    for part in chord.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "super" | "mod4" if !preview => push_unique(&mut mods, "<Super>"),
            "super" | "mod4" | "ctrl" | "control" => push_unique(&mut mods, "<Control>"),
            "shift" => push_unique(&mut mods, "<Shift>"),
            "alt" | "mod1" => push_unique(&mut mods, "<Alt>"),
            _ if key.is_none() => key = Some(part),
            _ => return None,
        }
    }
    let key = key?;

    if key.contains(['{', '}', ';', ' ']) || mods.is_empty() {
        return None;
    }
    Some(format!("{mods}{key}"))
}

fn push_unique(mods: &mut String, m: &str) {
    if !mods.contains(m) {
        mods.push_str(m);
    }
}

pub fn preview_keycap(cap: String) -> String {
    if cap == "Super" { "Ctrl".into() } else { cap }
}

pub fn preview_label(chord: &str) -> String {
    shortcuts::keycaps(chord).into_iter().map(preview_keycap).collect::<Vec<_>>().join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_modifiers() {
        assert_eq!(accel_for("super + Return", true).as_deref(), Some("<Control>Return"));
        assert_eq!(accel_for("super + shift + 3", true).as_deref(), Some("<Control><Shift>3"));
        assert_eq!(accel_for("alt + space", true).as_deref(), Some("<Alt>space"));
        assert_eq!(accel_for("super + slash", false).as_deref(), Some("<Super>slash"));
        assert_eq!(accel_for("ctrl + super + q", false).as_deref(), Some("<Control><Super>q"));
    }

    #[test]
    fn rejects_sxhkd_only_syntax() {
        assert_eq!(accel_for("super + {1-9}", true), None);
        assert_eq!(accel_for("Return", true), None);
        assert_eq!(accel_for("super + a + b", true), None);
    }

    #[test]
    fn labels() {
        assert_eq!(preview_label("super + shift + comma"), "Ctrl+Shift+,");
        assert_eq!(preview_label("super + Return"), "Ctrl+Enter");
    }
}
