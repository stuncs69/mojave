use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use mojave_core::system::AppEntry;

const DESKTOP_NAME: &str = "Mojave";

const MAX_DEPTH: usize = 8;

pub fn parse(id: &str, text: &str) -> Option<AppEntry> {
    parse_entry(id, text, true)
}

fn parse_entry(id: &str, text: &str, menu: bool) -> Option<AppEntry> {
    let mut kind = None;
    let mut entry = AppEntry { id: id.to_owned(), ..AppEntry::default() };
    let mut exec = None;
    let mut hidden = false;
    let mut only_show_in: Option<Vec<String>> = None;
    let mut not_show_in = Vec::new();

    for (key, value) in main_keys(text) {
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
            "Hidden" => hidden |= value == "true",
            "NoDisplay" => hidden |= menu && value == "true",
            "MimeType" => entry.mime_types = list(value),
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

fn env_path(key: &str) -> Option<OsString> {
    std::env::var_os(key).filter(|v| !v.is_empty())
}

pub fn xdg_data_dirs() -> Vec<PathBuf> {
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
    scan_with(dirs, true)
}

pub fn scan_handlers(dirs: &[PathBuf]) -> Vec<AppEntry> {
    scan_with(dirs, false)
}

fn scan_with(dirs: &[PathBuf], menu: bool) -> Vec<AppEntry> {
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
                && let Some(app) = parse_entry(&id, &text, menu)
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
    let mut kind = None;
    let mut name = String::new();
    let mut comment = None;
    let mut exec = None;
    let mut hidden = false;

    for (key, value) in main_keys(text) {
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

pub const AUTOSTART_CONFIG_DIRS: [&str; 2] = ["/etc/xdg", "/usr/local/etc/xdg"];

const HIDE_KEYS: [&str; 2] = ["Hidden", "X-GNOME-Autostart-enabled"];

#[derive(Debug, Clone, PartialEq)]
pub struct AutostartEntry {
    pub app: AppEntry,
    pub enabled: bool,
    pub user: bool,
    pub system: Option<PathBuf>,
}

pub fn autostart_user_dir() -> Option<PathBuf> {
    env_path("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env_path("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|d| d.join("autostart"))
}

pub fn autostart_system_dirs() -> Vec<PathBuf> {
    match env_path("XDG_CONFIG_DIRS") {
        Some(list) => std::env::split_paths(&list).filter(|p| p.is_absolute()).map(|p| p.join("autostart")).collect(),
        None => AUTOSTART_CONFIG_DIRS.iter().map(|d| Path::new(d).join("autostart")).collect(),
    }
}

pub fn current_desktops() -> Vec<String> {
    match std::env::var("XDG_CURRENT_DESKTOP") {
        Ok(list) if !list.trim().is_empty() => list.split(':').filter(|d| !d.is_empty()).map(str::to_owned).collect(),
        _ => vec![DESKTOP_NAME.to_owned()],
    }
}

#[derive(Default)]
struct Autostart {
    app: AppEntry,
    kind: Option<String>,
    exec: Option<String>,
    try_exec: Option<String>,
    hidden: bool,
    disabled: bool,
    only_show_in: Option<Vec<String>>,
    not_show_in: Vec<String>,
}

fn parse_autostart(id: &str, text: &str) -> Autostart {
    let mut a = Autostart { app: AppEntry { id: id.to_owned(), ..AppEntry::default() }, ..Autostart::default() };
    for (key, value) in main_keys(text) {
        match key {
            "Type" => a.kind = Some(value.to_owned()),
            "Name" => a.app.name = unescape(value),
            "Comment" => a.app.comment = non_empty(unescape(value)),
            "Icon" => a.app.icon = non_empty(unescape(value)),
            "Exec" => a.exec = Some(unescape(value)),
            "TryExec" => a.try_exec = non_empty(unescape(value)),
            "Terminal" => a.app.terminal = value == "true",
            "Hidden" => a.hidden = value == "true",
            "X-GNOME-Autostart-enabled" => a.disabled = value == "false",
            "OnlyShowIn" => a.only_show_in = Some(list(value)),
            "NotShowIn" => a.not_show_in = list(value),
            _ => {}
        }
    }
    a
}

pub fn scan_autostart(user: Option<&Path>, system: &[PathBuf], desktops: &[String]) -> Vec<AutostartEntry> {
    let mut files: BTreeMap<String, Vec<(bool, PathBuf)>> = BTreeMap::new();
    let dirs = user.map(|u| (true, u)).into_iter().chain(system.iter().map(|d| (false, d.as_path())));
    for (is_user, dir) in dirs {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        for path in entries.flatten().map(|e| e.path()) {
            if path.extension().is_some_and(|e| e == "desktop")
                && let Some(id) = path.file_name().and_then(|n| n.to_str())
            {
                files.entry(id.to_owned()).or_default().push((is_user, path));
            }
        }
    }

    let mut out = Vec::new();
    for (id, chain) in files {
        let read = |p: &Path| fs::read_to_string(p).ok().map(|t| parse_autostart(&id, &t));
        let Some(top) = read(&chain[0].1) else { continue };
        let a = if top.exec.is_none()
            && let Some(lower) = chain[1..].iter().find_map(|(_, p)| read(p).filter(|a| a.exec.is_some()))
        {
            Autostart { hidden: top.hidden, disabled: top.disabled, ..lower }
        } else {
            top
        };
        let shown = a.only_show_in.as_ref().is_none_or(|l| l.iter().any(|d| desktops.contains(d)))
            && !a.not_show_in.iter().any(|d| desktops.contains(d));
        if !matches!(a.kind.as_deref(), None | Some("Application"))
            || a.app.name.is_empty()
            || !shown
            || a.try_exec.as_deref().is_some_and(|t| !executable(t))
        {
            continue;
        }
        let Some(exec) = a.exec.as_deref().map(strip_field_codes).filter(|e| !e.is_empty()) else { continue };
        out.push(AutostartEntry {
            app: AppEntry { exec, ..a.app },
            enabled: !a.hidden && !a.disabled,
            user: chain[0].0,
            system: chain.iter().find(|(u, _)| !u).map(|(_, p)| p.clone()),
        });
    }
    out.sort_by(|a, b| a.app.name.to_lowercase().cmp(&b.app.name.to_lowercase()).then_with(|| a.app.id.cmp(&b.app.id)));
    out
}

pub fn set_autostart_enabled(user_dir: &Path, entry: &AutostartEntry, enabled: bool) -> io::Result<()> {
    let target = user_dir.join(&entry.app.id);
    let own = if entry.user { Some(fs::read_to_string(&target)?) } else { None };
    let system = entry.system.as_deref().map(fs::read_to_string).transpose()?;
    let stub = own.as_deref().is_some_and(|t| visible_keys(t).is_empty());
    if enabled
        && let (Some(own), Some(sys)) = (&own, &system)
        && !main_keys(sys).any(hides)
        && (stub || visible_keys(own) == visible_keys(sys))
    {
        return fs::remove_file(&target);
    }
    let base = if stub { system.as_ref() } else { own.as_ref().or(system.as_ref()) };
    let base =
        base.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{}: no desktop file", entry.app.id)))?;
    let mut text = set_key(base, "Hidden", Some(if enabled { "false" } else { "true" }));
    if enabled {
        text = set_key(&text, "X-GNOME-Autostart-enabled", None);
    }
    fs::create_dir_all(user_dir)?;
    fs::write(target, text)
}

pub fn add_autostart(user_dir: &Path, app: &AppEntry, data_dirs: &[PathBuf]) -> io::Result<()> {
    let (name, text) = match find_application(data_dirs, &app.id) {
        Some(path) => (app.id.clone(), set_key(&fs::read_to_string(path)?, "Hidden", None)),
        None => {
            let slug: String =
                app.name.chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
            let mut text = format!(
                "[Desktop Entry]\nType=Application\nName={}\nExec={}\n",
                escape(&app.name),
                escape(&app.exec).replace('%', "%%")
            );
            for (key, value) in [("Comment", &app.comment), ("Icon", &app.icon)] {
                if let Some(v) = value {
                    text.push_str(&format!("{key}={}\n", escape(v)));
                }
            }
            if app.terminal {
                text.push_str("Terminal=true\n");
            }
            (format!("{slug}.desktop"), text)
        }
    };
    fs::create_dir_all(user_dir)?;
    fs::write(user_dir.join(name), text)
}

pub fn find_application(dirs: &[PathBuf], id: &str) -> Option<PathBuf> {
    dirs.iter().find_map(|dir| {
        let root = dir.join("applications");
        let mut files = Vec::new();
        collect(&root, &root, 0, &mut files);
        files.into_iter().find(|(i, _)| i == id).map(|(_, p)| p)
    })
}

pub fn set_key(text: &str, key: &str, value: Option<&str>) -> String {
    let mut out = String::with_capacity(text.len() + key.len() + 8);
    let mut in_main = false;
    let mut insert_at = None;
    let mut done = value.is_none();
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_main = t == "[Desktop Entry]";
        } else if in_main && t.split_once('=').is_some_and(|(k, _)| k.trim_end() == key) {
            if let Some(v) = value.filter(|_| !done) {
                out.push_str(&format!("{key}={v}\n"));
                insert_at = Some(out.len());
                done = true;
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
        if in_main && !t.is_empty() {
            insert_at = Some(out.len());
        }
    }
    if let Some(v) = value.filter(|_| !done) {
        let line = format!("{key}={v}\n");
        match insert_at {
            Some(i) => out.insert_str(i, &line),
            None => out.push_str(&format!("[Desktop Entry]\n{line}")),
        }
    }
    out
}

fn hides((key, value): (&str, &str)) -> bool {
    (key == "Hidden" && value == "true") || (key == "X-GNOME-Autostart-enabled" && value == "false")
}

fn visible_keys(text: &str) -> Vec<(&str, &str)> {
    let mut keys: Vec<_> = main_keys(text).filter(|(k, _)| !HIDE_KEYS.contains(k)).collect();
    keys.sort_unstable();
    keys
}

fn executable(program: &str) -> bool {
    let ok = |p: &Path| fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if program.contains('/') {
        return ok(Path::new(program));
    }
    env_path("PATH").is_some_and(|path| std::env::split_paths(&path).any(|d| ok(&d.join(program))))
}

fn main_keys(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut in_main = false;
    text.lines().filter_map(move |line| {
        let line = line.trim();
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            return None;
        }
        if !in_main || line.starts_with('#') {
            return None;
        }
        let (key, value) = line.split_once('=')?;
        Some((key.trim_end(), value.trim_start()))
    })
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

fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\n', "\\n")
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
    fn menu_hidden_apps_still_handle_files() {
        let text = "[Desktop Entry]\nType=Application\nName=Files\nExec=mojave-files %f\nNoDisplay=true\n\
                    MimeType=inode/directory;\n";
        assert_eq!(parse("files.desktop", text), None);
        let app = parse_entry("files.desktop", text, false).unwrap();
        assert_eq!(
            (app.exec.as_str(), app.mime_types.as_slice()),
            ("mojave-files", &["inode/directory".to_owned()][..])
        );
        assert_eq!(parse_entry("gone.desktop", &text.replace("NoDisplay", "Hidden"), false), None);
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

    fn temp(name: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("mojave-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        base
    }

    const BLUEMAN: &str = "[Desktop Entry]\nType=Application\nName=Blueman Applet\nComment=Blueman Bluetooth \
                           Manager\nIcon=blueman\nExec=blueman-applet %U\nNotShowIn=KDE;\n";

    fn desktops() -> Vec<String> {
        vec!["Mojave".into()]
    }

    #[test]
    fn scan_autostart_applies_overrides_and_filters() {
        let base = temp("autostart-scan");
        let (user, etc, local) = (base.join("user"), base.join("etc"), base.join("local"));
        for d in [&user, &etc, &local] {
            fs::create_dir_all(d).unwrap();
        }
        let tool = base.join("kdeconnectd");
        fs::write(&tool, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        let entry = |name: &str, extra: &str| {
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec={}\n{extra}", name.to_lowercase())
        };

        fs::write(local.join("blueman.desktop"), BLUEMAN).unwrap();
        fs::write(user.join("blueman.desktop"), "[Desktop Entry]\nHidden=true\n").unwrap();
        fs::write(etc.join("pulseaudio.desktop"), entry("PulseAudio", "")).unwrap();
        fs::write(local.join("pulseaudio.desktop"), entry("Old Pulse", "")).unwrap();
        fs::write(local.join("gnome-keyring-ssh.desktop"), entry("Keyring", "OnlyShowIn=GNOME;Unity;MATE;\n")).unwrap();
        fs::write(local.join("not-mojave.desktop"), entry("Nope", "NotShowIn=Mojave;\n")).unwrap();
        fs::write(local.join("mojave-only.desktop"), entry("Ours", "OnlyShowIn=Mojave;\n")).unwrap();
        fs::write(local.join("missing.desktop"), entry("Missing", "TryExec=/nonexistent/mojave-tool\n")).unwrap();
        fs::write(local.join("kdeconnect.desktop"), entry("KDE Connect", &format!("TryExec={}\n", tool.display())))
            .unwrap();
        fs::write(local.join("tracker.desktop"), entry("Tracker", "X-GNOME-Autostart-enabled=false\n")).unwrap();
        fs::write(local.join("link.desktop"), "[Desktop Entry]\nType=Link\nName=Link\nURL=http://x\n").unwrap();
        fs::write(user.join("mine.desktop"), entry("Mine", "Terminal=true\n")).unwrap();

        let found = scan_autostart(Some(&user), &[etc.clone(), local.clone(), base.join("missing")], &desktops());
        fs::remove_dir_all(&base).unwrap();
        let summary: Vec<_> =
            found.iter().map(|e| (e.app.id.as_str(), e.app.name.as_str(), e.app.exec.as_str(), e.enabled)).collect();
        assert_eq!(
            summary,
            [
                ("blueman.desktop", "Blueman Applet", "blueman-applet", false),
                ("kdeconnect.desktop", "KDE Connect", "kde connect", true),
                ("mine.desktop", "Mine", "mine", true),
                ("mojave-only.desktop", "Ours", "ours", true),
                ("pulseaudio.desktop", "PulseAudio", "pulseaudio", true),
                ("tracker.desktop", "Tracker", "tracker", false),
            ]
        );
        let blueman = &found[0];
        assert!(blueman.user);
        assert_eq!(blueman.system, Some(local.join("blueman.desktop")));
        assert_eq!(blueman.app.comment.as_deref(), Some("Blueman Bluetooth Manager"));
        assert_eq!(found[4].system, Some(etc.join("pulseaudio.desktop")));
        assert!(found[2].user && found[2].system.is_none() && found[2].app.terminal);
    }

    #[test]
    fn toggling_a_system_entry_writes_and_removes_the_user_override() {
        let base = temp("autostart-toggle");
        let (user, system) = (base.join("user"), base.join("system"));
        fs::create_dir_all(&system).unwrap();
        fs::write(system.join("blueman.desktop"), BLUEMAN).unwrap();
        let scan = || scan_autostart(Some(&user), std::slice::from_ref(&system), &desktops()).remove(0);

        set_autostart_enabled(&user, &scan(), false).unwrap();
        let copy = fs::read_to_string(user.join("blueman.desktop")).unwrap();
        assert_eq!(copy, format!("{BLUEMAN}Hidden=true\n"));
        let off = scan();
        assert!(!off.enabled && off.user);

        set_autostart_enabled(&user, &off, true).unwrap();
        assert!(!user.join("blueman.desktop").exists());
        assert!(scan().enabled);

        fs::write(user.join("blueman.desktop"), "[Desktop Entry]\nHidden=true\n").unwrap();
        set_autostart_enabled(&user, &scan(), true).unwrap();
        assert!(!user.join("blueman.desktop").exists());

        fs::write(user.join("blueman.desktop"), BLUEMAN.replace("blueman-applet %U", "blueman-applet --debug"))
            .unwrap();
        set_autostart_enabled(&user, &scan(), false).unwrap();
        set_autostart_enabled(&user, &scan(), true).unwrap();
        let kept = fs::read_to_string(user.join("blueman.desktop")).unwrap();
        assert!(kept.contains("Exec=blueman-applet --debug\n") && kept.contains("Hidden=false\n"));
        assert_eq!(scan().app.exec, "blueman-applet --debug");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn enabling_an_entry_disabled_by_default_writes_a_user_copy() {
        let base = temp("autostart-default-off");
        let (user, system) = (base.join("user"), base.join("system"));
        fs::create_dir_all(&system).unwrap();
        let text =
            "[Desktop Entry]\nType=Application\nName=Tracker\nExec=tracker-miner\nX-GNOME-Autostart-enabled=false\n";
        fs::write(system.join("tracker.desktop"), text).unwrap();
        let scan = || scan_autostart(Some(&user), std::slice::from_ref(&system), &desktops()).remove(0);

        set_autostart_enabled(&user, &scan(), true).unwrap();
        let copy = fs::read_to_string(user.join("tracker.desktop")).unwrap();
        assert_eq!(copy, "[Desktop Entry]\nType=Application\nName=Tracker\nExec=tracker-miner\nHidden=false\n");
        assert!(scan().enabled);
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn set_key_edits_only_the_main_group() {
        let text = "# comment\n[Desktop Entry]\nName=X\nHidden=true\n\n[Desktop Action new]\nHidden=true\n";
        assert_eq!(
            set_key(text, "Hidden", Some("false")),
            "# comment\n[Desktop Entry]\nName=X\nHidden=false\n\n[Desktop Action new]\nHidden=true\n"
        );
        assert_eq!(
            set_key(text, "Hidden", None),
            "# comment\n[Desktop Entry]\nName=X\n\n[Desktop Action new]\nHidden=true\n"
        );
        assert_eq!(
            set_key("[Desktop Entry]\nName=X\n\n[Desktop Action a]\nName=A", "Exec", Some("x")),
            "[Desktop Entry]\nName=X\nExec=x\n\n[Desktop Action a]\nName=A\n"
        );
        assert_eq!(set_key("", "Hidden", Some("true")), "[Desktop Entry]\nHidden=true\n");
    }

    #[test]
    fn add_autostart_copies_the_desktop_file_or_writes_one() {
        let base = temp("autostart-add");
        let (user, data) = (base.join("user"), base.join("data"));
        fs::create_dir_all(data.join("applications/kde")).unwrap();
        let konsole = "[Desktop Entry]\nType=Application\nName=Konsole\nExec=konsole\nHidden=true\nX-KDE-Thing=1\n";
        fs::write(data.join("applications/kde/konsole.desktop"), konsole).unwrap();

        let app = |id: &str, name: &str, exec: &str| AppEntry {
            id: id.into(),
            name: name.into(),
            exec: exec.into(),
            ..AppEntry::default()
        };
        add_autostart(&user, &app("kde-konsole.desktop", "Konsole", "konsole"), std::slice::from_ref(&data)).unwrap();
        add_autostart(&user, &app("/Applications/Stats.app", "My Stats", "/Applications/Stats.app"), &[]).unwrap();
        add_autostart(&user, &app("bar", "Bar", r"printf 100% \done"), &[]).unwrap();

        let found = scan_autostart(Some(&user), &[], &desktops());
        fs::remove_dir_all(&base).unwrap();
        let summary: Vec<_> = found.iter().map(|e| (e.app.id.as_str(), e.app.exec.as_str(), e.enabled)).collect();
        assert_eq!(
            summary,
            [
                ("bar.desktop", r"printf 100% \done", true),
                ("kde-konsole.desktop", "konsole", true),
                ("my-stats.desktop", "/Applications/Stats.app", true),
            ]
        );
    }
}
