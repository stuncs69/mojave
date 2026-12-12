use mojave_core::config::{Action, Keybinding};

pub const MODIFIERS: [&str; 12] =
    ["super", "alt", "ctrl", "shift", "hyper", "meta", "mod1", "mod2", "mod3", "mod4", "mod5", "mode_switch"];

pub fn keycaps(chord: &str) -> Vec<String> {
    chord.split('+').map(str::trim).filter(|p| !p.is_empty()).map(key_name).collect()
}

pub fn chord_label(chord: &str) -> String {
    keycaps(chord).join(" + ")
}

pub fn key_name(key: &str) -> String {
    let key = key.trim_start_matches(['@', '~']);
    let name = match key.to_ascii_lowercase().as_str() {
        "super" | "mod4" => "Super",
        "shift" => "Shift",
        "ctrl" | "control" => "Ctrl",
        "alt" | "mod1" => "Alt",
        "hyper" => "Hyper",
        "meta" => "Meta",
        "mode_switch" => "AltGr",
        "return" | "kp_enter" => "Enter",
        "space" => "Space",
        "escape" => "Esc",
        "backspace" => "Backspace",
        "prior" | "page_up" => "Page Up",
        "next" | "page_down" => "Page Down",
        "left" => "←",
        "right" => "→",
        "up" => "↑",
        "down" => "↓",
        "caps_lock" => "Caps Lock",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "backslash" => "\\",
        "semicolon" => ";",
        "colon" => ":",
        "apostrophe" => "'",
        "quotedbl" => "\"",
        "grave" => "`",
        "asciitilde" => "~",
        "minus" => "-",
        "underscore" => "_",
        "equal" => "=",
        "plus" => "+",
        "bracketleft" => "[",
        "bracketright" => "]",
        "braceleft" => "{",
        "braceright" => "}",
        "parenleft" => "(",
        "parenright" => ")",
        "less" => "<",
        "greater" => ">",
        "question" => "?",
        "exclam" => "!",
        "at" => "@",
        "numbersign" => "#",
        "dollar" => "$",
        "percent" => "%",
        "asciicircum" => "^",
        "ampersand" => "&",
        "asterisk" => "*",
        "bar" => "|",
        "xf86audioraisevolume" => "Volume Up",
        "xf86audiolowervolume" => "Volume Down",
        "xf86audiomute" => "Mute",
        "xf86audiomicmute" => "Mic Mute",
        "xf86audioplay" => "Play",
        "xf86audiopause" => "Pause",
        "xf86audiostop" => "Stop",
        "xf86audionext" => "Next Track",
        "xf86audioprev" => "Previous Track",
        "xf86monbrightnessup" => "Brightness Up",
        "xf86monbrightnessdown" => "Brightness Down",
        "xf86kbdbrightnessup" => "Keyboard Light Up",
        "xf86kbdbrightnessdown" => "Keyboard Light Down",
        "xf86wlan" => "Wi-Fi",
        "xf86www" => "Browser",
        "xf86poweroff" => "Power",
        _ => return spell_out(key),
    };
    name.into()
}

fn spell_out(key: &str) -> String {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return c.to_uppercase().collect();
    }
    let key = key.strip_prefix("XF86").unwrap_or(key);
    let mut out = String::with_capacity(key.len() + 4);
    let mut prev_lower = false;
    for c in key.chars() {
        if c == '_' {
            out.push(' ');
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower {
            out.push(' ');
        }
        if out.is_empty() || out.ends_with(' ') {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
        prev_lower = c.is_ascii_lowercase();
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Apps,
    Windows,
    Workspaces,
    Media,
    Screenshots,
    Session,
    Commands,
}

impl Group {
    pub const ALL: [Group; 7] = [
        Group::Apps,
        Group::Windows,
        Group::Workspaces,
        Group::Media,
        Group::Screenshots,
        Group::Session,
        Group::Commands,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Group::Apps => "Apps",
            Group::Windows => "Windows",
            Group::Workspaces => "Workspaces",
            Group::Media => "Media & hardware",
            Group::Screenshots => "Screenshots",
            Group::Session => "Session & desktop",
            Group::Commands => "Commands",
        }
    }

    fn of(action: &Action) -> Group {
        match action {
            Action::Launcher
            | Action::Terminal
            | Action::ControlCenter
            | Action::Notifications
            | Action::Settings
            | Action::Files
            | Action::Monitor => Group::Apps,
            Action::Focus(_) | Action::Swap(_) | Action::Close | Action::ToggleMonocle | Action::SwitchWindow => {
                Group::Windows
            }
            Action::Workspace(_) | Action::MoveToWorkspace(_) => Group::Workspaces,
            Action::VolumeUp
            | Action::VolumeDown
            | Action::ToggleMute
            | Action::BrightnessUp
            | Action::BrightnessDown
            | Action::MediaPlayPause
            | Action::MediaNext
            | Action::MediaPrevious => Group::Media,
            Action::Screenshot(_) => Group::Screenshots,
            Action::Shortcuts | Action::NextPhase | Action::Lock | Action::Logout => Group::Session,
            Action::Exec(_) => Group::Commands,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub chords: Vec<Vec<String>>,
}

pub fn overview(bindings: &[Keybinding]) -> Vec<(Group, Vec<Row>)> {
    let mut merged: Vec<(&Action, Vec<Vec<String>>)> = Vec::new();
    for kb in bindings {
        let caps = keycaps(&kb.chord);
        match merged.iter_mut().find(|(a, _)| **a == kb.action) {
            Some((_, chords)) => chords.push(caps),
            None => merged.push((&kb.action, vec![caps])),
        }
    }
    Group::ALL
        .into_iter()
        .filter_map(|group| {
            let entries = merged.iter().filter(|(a, _)| Group::of(a) == group);
            let rows: Vec<Row> = if group == Group::Workspaces {
                let numbered = |pick: fn(&Action) -> Option<u32>| {
                    collapse(entries.clone().filter_map(|(a, c)| Some((pick(a)?, *a, c))).collect())
                };
                let mut rows = numbered(|a| if let Action::Workspace(n) = a { Some(*n) } else { None });
                rows.extend(numbered(|a| if let Action::MoveToWorkspace(n) = a { Some(*n) } else { None }));
                rows
            } else {
                entries.map(|(a, chords)| Row { label: a.label(), chords: chords.clone() }).collect()
            };
            (!rows.is_empty()).then_some((group, rows))
        })
        .collect()
}

fn collapse(mut entries: Vec<(u32, &Action, &Vec<Vec<String>>)>) -> Vec<Row> {
    entries.sort_by_key(|(n, ..)| *n);
    let prefix = |n: u32, chords: &[Vec<String>]| match chords {
        [caps] if caps.last().is_some_and(|k| *k == n.to_string()) => Some(caps[..caps.len() - 1].to_vec()),
        _ => None,
    };
    let mut rows = Vec::new();
    let mut i = 0;
    while i < entries.len() {
        let (first, action, chords) = entries[i];
        let mut end = i + 1;
        if let Some(p) = prefix(first, chords) {
            while let Some(&(n, _, c)) = entries.get(end)
                && n == entries[end - 1].0 + 1
                && prefix(n, c).as_ref() == Some(&p)
            {
                end += 1;
            }
            if end - i > 1 {
                let last = entries[end - 1].0;
                let label = action.label();
                let base = label.strip_suffix(&first.to_string()).unwrap_or(&label);
                let mut caps = p;
                caps.push(format!("{first}–{last}"));
                rows.push(Row { label: format!("{base}{first}–{last}"), chords: vec![caps] });
                i = end;
                continue;
            }
        }
        rows.push(Row { label: action.label(), chords: chords.clone() });
        i += 1;
    }
    rows
}

#[cfg(test)]
mod tests {
    use mojave_core::config::{Keybindings, ScreenshotMode};

    use super::*;

    #[test]
    fn keycap_names() {
        assert_eq!(chord_label("super + shift + s"), "Super + Shift + S");
        assert_eq!(chord_label("super + slash"), "Super + /");
        assert_eq!(chord_label("super + comma"), "Super + ,");
        assert_eq!(chord_label("super + Return"), "Super + Enter");
        assert_eq!(chord_label("super + space"), "Super + Space");
        assert_eq!(chord_label("mod1 + Escape"), "Alt + Esc");
        assert_eq!(chord_label("XF86AudioRaiseVolume"), "Volume Up");
        assert_eq!(chord_label("XF86MonBrightnessUp"), "Brightness Up");
        assert_eq!(chord_label("alt + Print"), "Alt + Print");
        assert_eq!(chord_label("super + F5"), "Super + F5");
        assert_eq!(chord_label("ctrl + Prior"), "Ctrl + Page Up");
        assert_eq!(chord_label("super + @Left"), "Super + ←");
    }

    #[test]
    fn unknown_keysyms_are_spelled_out() {
        assert_eq!(key_name("XF86AudioRecord"), "Audio Record");
        assert_eq!(key_name("Scroll_Lock"), "Scroll Lock");
        assert_eq!(key_name("KP_Add"), "KP Add");
        assert_eq!(key_name("mod3"), "Mod3");
        assert_eq!(key_name("Print"), "Print");
    }

    fn kb(chord: &str, action: Action) -> Keybinding {
        Keybinding { chord: chord.into(), action }
    }

    #[test]
    fn defaults_are_grouped_and_workspaces_collapse() {
        let groups = overview(&Keybindings::default().0);
        let titles: Vec<_> = groups.iter().map(|(g, _)| *g).collect();
        assert_eq!(
            titles,
            [
                Group::Apps,
                Group::Windows,
                Group::Workspaces,
                Group::Media,
                Group::Screenshots,
                Group::Session,
                Group::Commands
            ]
        );
        let (_, ws) = &groups[2];
        assert_eq!(
            ws,
            &[
                Row { label: "Go to workspace 1–9".into(), chords: vec![vec!["Super".into(), "1–9".into()]] },
                Row { label: "Go to workspace 10".into(), chords: vec![vec!["Super".into(), "0".into()]] },
                Row {
                    label: "Move window to workspace 1–9".into(),
                    chords: vec![vec!["Super".into(), "Shift".into(), "1–9".into()]],
                },
                Row {
                    label: "Move window to workspace 10".into(),
                    chords: vec![vec!["Super".into(), "Shift".into(), "0".into()]],
                },
            ]
        );
        let (_, shots) = &groups[4];
        let area = shots.iter().find(|r| r.label == Action::Screenshot(ScreenshotMode::Area).label()).unwrap();
        assert_eq!(area.chords, [vec!["Shift", "Print"], vec!["Super", "Shift", "S"]]);
    }

    #[test]
    fn irregular_workspace_chords_stay_separate() {
        let rows = |b: &[Keybinding]| overview(b).into_iter().next().map(|(_, r)| r).unwrap();
        let labels = |r: Vec<Row>| r.into_iter().map(|r| r.label).collect::<Vec<_>>();
        let b = [
            kb("super + 3", Action::Workspace(3)),
            kb("super + 1", Action::Workspace(1)),
            kb("super + 2", Action::Workspace(2)),
            kb("super + 5", Action::Workspace(5)),
            kb("super + 0", Action::Workspace(10)),
        ];
        assert_eq!(labels(rows(&b)), ["Go to workspace 1–3", "Go to workspace 5", "Go to workspace 10"]);
        let b = [kb("super + 1", Action::Workspace(1)), kb("alt + 2", Action::Workspace(2))];
        assert_eq!(labels(rows(&b)), ["Go to workspace 1", "Go to workspace 2"]);
    }

    #[test]
    fn exec_bindings_get_their_own_group() {
        let groups = overview(&[kb("super + b", Action::Exec("firefox".into()))]);
        assert_eq!(
            groups,
            [(
                Group::Commands,
                vec![Row { label: "Run `firefox`".into(), chords: vec![vec!["Super".into(), "B".into()]] }]
            )]
        );
    }
}
