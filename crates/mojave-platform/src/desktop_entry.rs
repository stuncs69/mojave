use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use mojave_core::system::AppEntry;

const DESKTOP_NAME: &str = "Mojave";

const MAX_DEPTH: usize = 8;

pub fn parse(id: &str, text: &str) -> Option<AppEntry> {
    let mut in_main = false;
    let mut kind = None;
    let mut entry = AppEntry { id: id.to_owned(), ..AppEntry::default() };
    let mut exec = None;
    let mut hidden = false;
    let mut only_show_in: Option<Vec<String>> = None;
    let mut not_show_in = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim_end();
        let value = value.trim_start();
        match key {
            "Type" => kind = Some(value.to_owned()),
            "Name" => entry.name = unescape(value),
            "GenericName" => entry.generic_name = non_empty(unescape(value)),
            "Comment" => entry.comment = non_empty(unescape(value)),
            "Exec" => exec = Some(unescape(value)),
            "Icon" => entry.icon = non_empty(unescape(value)),
            "Keywords" => entry.keywords = list(value),
            "Categories" => entry.categories = list(value),
            "Terminal" => entry.terminal = value == "true",
            "NoDisplay" | "Hidden" => hidden |= value == "true",
            "OnlyShowIn" => only_show_in = Some(list(value)),
            "NotShowIn" => not_show_in = list(value),
            _ => {}
        }
    }

    if kind.as_deref() != Some("Application") || hidden || entry.name.is_empty() {
        return None;
    }
    if only_show_in.is_some_and(|l| !l.iter().any(|d| d == DESKTOP_NAME))
        || not_show_in.iter().any(|d| d == DESKTOP_NAME)
    {
        return None;
    }
    entry.exec = strip_field_codes(&exec?);
    (!entry.exec.is_empty()).then_some(entry)
}

pub fn xdg_data_dirs() -> Vec<PathBuf> {
    let env_path = |key: &str| std::env::var_os(key).filter(|v| !v.is_empty());
    let mut dirs = Vec::new();
    match env_path("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(home) => dirs.push(home),
        None => {
            if let Some(home) = env_path("HOME") {
                dirs.push(PathBuf::from(home).join(".local/share"));
            }
        }
    }
    match env_path("XDG_DATA_DIRS") {
        Some(list) => dirs.extend(std::env::split_paths(&list).filter(|p| p.is_absolute())),
        None => dirs.extend(["/usr/local/share", "/usr/share"].map(PathBuf::from)),
    }
    dirs
}

pub fn scan(dirs: &[PathBuf]) -> Vec<AppEntry> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for dir in dirs {
        let root = dir.join("applications");
        let mut files = Vec::new();
        collect(&root, &root, 0, &mut files);
        files.sort();
        for (id, path) in files {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Ok(text) = fs::read_to_string(&path)
                && let Some(app) = parse(&id, &text)
            {
                apps.push(app);
            }
        }
    }
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    apps
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionEntry {
    pub id: String,
    pub name: String,
    pub comment: Option<String>,
    pub exec: String,
}

pub const SESSION_DIRS: [&str; 2] = ["/usr/local/share/xsessions", "/usr/share/xsessions"];

pub fn parse_session(id: &str, text: &str) -> Option<SessionEntry> {
    let mut in_main = false;
    let mut kind = None;
    let mut name = String::new();
    let mut comment = None;
    let mut exec = None;
    let mut hidden = false;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim_end();
        let value = value.trim_start();
        match key {
            "Type" => kind = Some(value.to_owned()),
            "Name" => name = unescape(value),
            "Comment" => comment = non_empty(unescape(value)),
            "Exec" => exec = Some(unescape(value)),
            "NoDisplay" | "Hidden" => hidden |= value == "true",
            _ => {}
        }
    }

    if !matches!(kind.as_deref(), None | Some("XSession" | "Application")) || hidden || name.is_empty() {
        return None;
    }
    let exec = strip_field_codes(&exec?);
    (!exec.is_empty()).then(|| SessionEntry { id: id.to_owned(), name, comment, exec })
}

pub fn scan_sessions(dirs: &[PathBuf]) -> Vec<SessionEntry> {
    let mut seen = HashSet::new();
    let mut sessions = Vec::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        let mut files: Vec<PathBuf> =
            entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "desktop")).collect();
        files.sort();
        for path in files {
            let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else { continue };
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Ok(text) = fs::read_to_string(&path)
                && let Some(session) = parse_session(&id, &text)
            {
                sessions.push(session);
            }
        }
    }
    sessions.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    sessions
}

pub fn session_dirs() -> Vec<PathBuf> {
    match std::env::var("MOJAVE_SESSION_DIRS") {
        Ok(list) if !list.is_empty() => list.split(':').filter(|s| !s.is_empty()).map(PathBuf::from).collect(),
        _ => SESSION_DIRS.map(PathBuf::from).to_vec(),
    }
}

fn collect(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();

        let Ok(meta) = fs::metadata(&path) else { continue };
        if meta.is_dir() {
            if depth < MAX_DEPTH {
                collect(root, &path, depth + 1, out);
            }
        } else if path.extension().is_some_and(|e| e == "desktop")
            && let Ok(rel) = path.strip_prefix(root)
            && let Some(rel) = rel.to_str()
        {
            out.push((rel.replace('/', "-"), path));
        }
    }
}

fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn list(value: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.as_str().starts_with(';') => {
                chars.next();
                current.push(';');
            }
            ';' => items.push(std::mem::take(&mut current)),
            _ => current.push(c),
        }
    }
    items.push(current);
    items.into_iter().map(|s| unescape(s.trim())).filter(|s| !s.is_empty()).collect()
}

fn strip_field_codes(exec: &str) -> String {
    let mut out = String::with_capacity(exec.len());
    let mut chars = exec.chars().peekable();
    let mut quote: Option<char> = None;
    let mut pending_space = false;
    while let Some(c) = chars.next() {
        match c {
            '%' => {
                if chars.next() == Some('%') {
                    out.push('%');
                }
                continue;
            }
            c if quote.is_none() && c.is_whitespace() => {
                pending_space = !out.is_empty();
                continue;
            }
            _ => {}
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(c);
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some('"'), '\\') => {
                if let Some(&next) = chars.peek() {
                    out.push(next);
                    chars.next();
                }
            }
            (Some(q), c) if c == q => quote = None,
            (None, '\\') => {
                if let Some(&next) = chars.peek() {
                    out.push(next);
                    chars.next();
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIREFOX: &str = r#"
[Desktop Entry]
Version=1.0
Name=Firefox
Name[de]=Firefox Webbrowser
GenericName=Web Browser
Comment=Browse the World Wide Web
Exec=firefox %u
Icon=firefox
Terminal=false
Type=Application
Keywords=Internet;WWW;Browser;Web\;Explorer;
Categories=Network;WebBrowser;

[Desktop Action new-window]
Name=Open a New Window
Exec=firefox --new-window %u
Icon=other
"#;

    #[test]
    fn parses_main_group_only() {
        let app = parse("firefox.desktop", FIREFOX).unwrap();
        assert_eq!(app.id, "firefox.desktop");
        assert_eq!(app.name, "Firefox");
        assert_eq!(app.generic_name.as_deref(), Some("Web Browser"));
        assert_eq!(app.comment.as_deref(), Some("Browse the World Wide Web"));
        assert_eq!(app.exec, "firefox");
        assert_eq!(app.icon.as_deref(), Some("firefox"));
        assert_eq!(app.keywords, ["Internet", "WWW", "Browser", "Web;Explorer"]);
        assert_eq!(app.categories, ["Network", "WebBrowser"]);
        assert!(!app.terminal);
    }

    #[test]
    fn rejects_hidden_and_non_applications() {
        let base = "[Desktop Entry]\nName=X\nExec=x\n";
        assert!(parse("x", &format!("{base}Type=Application\n")).is_some());
        assert!(parse("x", &format!("{base}Type=Link\nURL=http://x\n")).is_none());
        assert!(parse("x", base).is_none());
        assert!(parse("x", &format!("{base}Type=Application\nNoDisplay=true\n")).is_none());
        assert!(parse("x", &format!("{base}Type=Application\nHidden=true\n")).is_none());
        assert!(parse("x", &format!("{base}Type=Application\nOnlyShowIn=GNOME;KDE;\n")).is_none());
        assert!(parse("x", &format!("{base}Type=Application\nOnlyShowIn=Mojave;\n")).is_some());
        assert!(parse("x", &format!("{base}Type=Application\nNotShowIn=Mojave;\n")).is_none());
        assert!(parse("x", "[Desktop Entry]\nType=Application\nName=No exec\n").is_none());
        assert!(parse("x", "[Other]\nType=Application\nName=X\nExec=x\n").is_none());
    }

    #[test]
    fn strips_field_codes_but_keeps_quoting() {
        assert_eq!(strip_field_codes("gimp-2.10 %U"), "gimp-2.10");
        assert_eq!(
            strip_field_codes("mpv --player-operation-mode=pseudo-gui -- %U"),
            "mpv --player-operation-mode=pseudo-gui --"
        );
        assert_eq!(strip_field_codes("app %i %c %k --flag %f"), "app --flag");
        assert_eq!(strip_field_codes("printf 100%% done"), "printf 100% done");
        assert_eq!(strip_field_codes(r#"sh -c "echo  \"%f\"  twice" %F"#), r#"sh -c "echo  \"\"  twice""#);
        assert_eq!(strip_field_codes("'/opt/My  App/run' %u"), "'/opt/My  App/run'");
    }

    #[test]
    fn exec_string_escapes_apply_before_quoting() {
        let text = "[Desktop Entry]\nType=Application\nName=Echo\nExec=sh -c \"echo \\\\\"hi\\\\\"\"\nTerminal=true\n";
        let app = parse("echo.desktop", text).unwrap();
        assert_eq!(app.exec, r#"sh -c "echo \"hi\"""#);
        assert!(app.terminal);
    }

    #[test]
    fn scan_uses_desktop_file_ids_and_first_dir_wins() {
        let base = std::env::temp_dir().join(format!("mojave-desktop-entry-{}", std::process::id()));
        let user = base.join("user");
        let system = base.join("system");
        let write = |dir: &Path, rel: &str, body: &str| {
            let path = dir.join("applications").join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        };
        let app =
            |name: &str| format!("[Desktop Entry]\nType=Application\nName={name}\nExec={}\n", name.to_lowercase());
        write(&user, "editor.desktop", "[Desktop Entry]\nType=Application\nName=Editor\nExec=ed\nHidden=true\n");
        write(&system, "editor.desktop", &app("Editor"));
        write(&system, "kde/konsole.desktop", &app("Konsole"));
        write(&system, "zathura.desktop", &app("Zathura"));
        write(&user, "browser.desktop", &app("browser"));
        write(&system, "notes.txt", "not an entry");

        let apps = scan(&[user, system]);
        fs::remove_dir_all(&base).unwrap();
        let ids: Vec<_> = apps.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["browser.desktop", "kde-konsole.desktop", "zathura.desktop"]);
    }

    #[test]
    fn parses_xsession_entries() {
        let text = "[Desktop Entry]\nType=XSession\nName=Xfce\nComment=Classic desktop\nExec=startxfce4 %U\n";
        let session = parse_session("xfce", text).unwrap();
        assert_eq!(
            session,
            SessionEntry {
                id: "xfce".into(),
                name: "Xfce".into(),
                comment: Some("Classic desktop".into()),
                exec: "startxfce4".into()
            }
        );
        assert!(parse_session("x", "[Desktop Entry]\nName=X\nExec=x\n").is_some());
        assert!(parse_session("x", "[Desktop Entry]\nType=Link\nName=X\nExec=x\n").is_none());
    }

    #[test]
    fn rejects_hidden_sessions_and_missing_exec() {
        assert!(parse_session("x", "[Desktop Entry]\nType=XSession\nName=X\nExec=x\nHidden=true\n").is_none());
        assert!(parse_session("x", "[Desktop Entry]\nType=XSession\nName=X\n").is_none());
        assert!(parse_session("x", "[Desktop Entry]\nType=XSession\nName=X\nExec=%U\n").is_none());
        assert!(parse_session("x", "[Desktop Entry]\nType=XSession\nExec=x\n").is_none());
    }

    #[test]
    fn scan_sessions_first_dir_wins() {
        let base = std::env::temp_dir().join(format!("mojave-xsessions-{}", std::process::id()));
        let local = base.join("local");
        let system = base.join("system");
        fs::create_dir_all(&local).unwrap();
        fs::create_dir_all(&system).unwrap();
        let entry = |name: &str, exec: &str| format!("[Desktop Entry]\nType=XSession\nName={name}\nExec={exec}\n");
        fs::write(local.join("mojave.desktop"), entry("Mojave", "/usr/local/bin/mojave-session")).unwrap();
        fs::write(system.join("mojave.desktop"), entry("Old Mojave", "old-session")).unwrap();
        fs::write(system.join("bspwm.desktop"), entry("bspwm", "bspwm")).unwrap();
        fs::write(system.join("readme.txt"), "not a session").unwrap();

        let sessions = scan_sessions(&[local, system, base.join("missing")]);
        fs::remove_dir_all(&base).unwrap();
        let ids: Vec<_> = sessions.iter().map(|s| (s.id.as_str(), s.exec.as_str())).collect();
        assert_eq!(ids, [("bspwm", "bspwm"), ("mojave", "/usr/local/bin/mojave-session")]);
    }
}
