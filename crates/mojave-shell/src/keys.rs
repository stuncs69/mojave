pub fn accel_for(chord: &str) -> Option<String> {
    let mut mods = String::new();
    let mut key = None;
    for part in chord.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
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

pub fn preview_label(chord: &str) -> String {
    chord
        .split('+')
        .map(str::trim)
        .map(|p| match p.to_ascii_lowercase().as_str() {
            "super" | "mod4" | "ctrl" | "control" => "Ctrl".to_string(),
            "shift" => "Shift".into(),
            "alt" | "mod1" => "Alt".into(),
            "return" => "Return".into(),
            "space" => "Space".into(),
            "comma" => ",".into(),
            _ => p.to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_modifiers() {
        assert_eq!(accel_for("super + Return").as_deref(), Some("<Control>Return"));
        assert_eq!(accel_for("super + shift + 3").as_deref(), Some("<Control><Shift>3"));
        assert_eq!(accel_for("alt + space").as_deref(), Some("<Alt>space"));
    }

    #[test]
    fn rejects_sxhkd_only_syntax() {
        assert_eq!(accel_for("super + {1-9}"), None);
        assert_eq!(accel_for("Return"), None);
        assert_eq!(accel_for("super + a + b"), None);
    }

    #[test]
    fn labels() {
        assert_eq!(preview_label("super + shift + comma"), "Ctrl+Shift+,");
    }
}
