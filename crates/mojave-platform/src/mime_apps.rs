use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use mojave_core::system::AppEntry;

const DEFAULT_GROUP: &str = "[Default Applications]";

pub type Defaults = BTreeMap<String, Vec<String>>;

#[derive(Debug)]
pub struct Category {
    pub id: &'static str,
    pub title: &'static str,
    pub mime_types: &'static [&'static str],
}

pub const CATEGORIES: &[Category] = &[
    Category {
        id: "browser",
        title: "Web browser",
        mime_types: &["x-scheme-handler/http", "x-scheme-handler/https", "text/html", "application/xhtml+xml"],
    },
    Category { id: "email", title: "Email", mime_types: &["x-scheme-handler/mailto", "message/rfc822"] },
    Category { id: "files", title: "File manager", mime_types: &["inode/directory"] },
    Category { id: "editor", title: "Text editor", mime_types: &["text/plain", "text/markdown", "text/x-log"] },
    Category {
        id: "images",
        title: "Image viewer",
        mime_types: &["image/png", "image/jpeg", "image/gif", "image/webp", "image/bmp", "image/tiff", "image/svg+xml"],
    },
    Category {
        id: "video",
        title: "Video",
        mime_types: &[
            "video/mp4",
            "video/x-matroska",
            "video/webm",
            "video/mpeg",
            "video/quicktime",
            "video/x-msvideo",
            "video/ogg",
        ],
    },
    Category {
        id: "music",
        title: "Music",
        mime_types: &[
            "audio/mpeg",
            "audio/flac",
            "audio/ogg",
            "audio/x-vorbis+ogg",
            "audio/mp4",
            "audio/x-wav",
            "audio/aac",
        ],
    },
    Category { id: "pdf", title: "PDF viewer", mime_types: &["application/pdf"] },
];

impl Category {
    pub fn handlers<'a>(&self, apps: &'a [AppEntry]) -> Vec<&'a AppEntry> {
        apps.iter().filter(|a| a.mime_types.iter().any(|m| self.mime_types.contains(&m.as_str()))).collect()
    }

    pub fn current<'a>(&self, defaults: &'a Defaults) -> Option<&'a str> {
        self.mime_types.iter().find_map(|m| defaults.get(*m)?.first().map(String::as_str))
    }

    pub fn changes<'a>(&self, app: Option<&'a AppEntry>) -> Vec<(&'static str, Option<&'a str>)> {
        match app {
            Some(app) => self
                .mime_types
                .iter()
                .filter(|m| app.mime_types.iter().any(|d| d == *m))
                .map(|m| (*m, Some(app.id.as_str())))
                .collect(),
            None => self.mime_types.iter().map(|m| (*m, None)).collect(),
        }
    }
}

pub fn terminals(apps: &[AppEntry]) -> Vec<&AppEntry> {
    apps.iter().filter(|a| a.categories.iter().any(|c| c == "TerminalEmulator")).collect()
}

fn group_header(line: &str) -> Option<&str> {
    (line.starts_with('[') && line.ends_with(']')).then_some(line)
}

fn entry(line: &str) -> Option<(&str, &str)> {
    if line.starts_with('#') {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), value.trim()))
}

pub fn parse(text: &str) -> Defaults {
    let mut out = Defaults::new();
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if let Some(header) = group_header(line) {
            inside = header == DEFAULT_GROUP;
        } else if inside && let Some((key, value)) = entry(line) {
            let ids = value.split(';').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
            out.entry(key.to_owned()).or_insert(ids);
        }
    }
    out
}

pub fn merge(text: &str, changes: &[(&str, Option<&str>)]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut done = vec![false; changes.len()];
    let (mut inside, mut first, mut insert_at) = (false, false, None);
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(header) = group_header(line) {
            inside = header == DEFAULT_GROUP;
            first = inside && insert_at.is_none();
            out.push(raw.to_owned());
            if first {
                insert_at = Some(out.len());
            }
            continue;
        }
        if inside
            && let Some((key, _)) = entry(line)
            && let Some(i) = changes.iter().position(|(m, _)| *m == key)
        {
            if !std::mem::replace(&mut done[i], true)
                && let Some(app) = changes[i].1
            {
                out.push(format!("{key}={app};"));
                if first {
                    insert_at = Some(out.len());
                }
            }
            continue;
        }
        out.push(raw.to_owned());
        if first && !line.is_empty() {
            insert_at = Some(out.len());
        }
    }
    let missing: Vec<String> = changes
        .iter()
        .zip(&done)
        .filter(|(_, done)| !**done)
        .filter_map(|((m, app), _)| app.map(|a| format!("{m}={a};")))
        .collect();
    match insert_at {
        Some(at) => {
            out.splice(at..at, missing);
        }
        None if !missing.is_empty() => {
            if out.last().is_some_and(|l| !l.trim().is_empty()) {
                out.push(String::new());
            }
            out.push(DEFAULT_GROUP.to_owned());
            out.extend(missing);
        }
        None => {}
    }
    let mut text = out.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    text
}

pub fn user_list() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join(".config")))?;
    Some(config.join("mimeapps.list"))
}

pub fn read(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        other => other,
    }
}

pub fn write(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("list.{}.tmp", std::process::id()));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

#[cfg(any(target_os = "freebsd", test))]
pub(crate) struct Xdg {
    pub list: Option<PathBuf>,
}

#[cfg(any(target_os = "freebsd", test))]
impl Xdg {
    fn list(&self) -> crate::Result<&Path> {
        self.list.as_deref().ok_or(crate::PlatformError::Command("neither XDG_CONFIG_HOME nor HOME is set".into()))
    }
}

#[cfg(any(target_os = "freebsd", test))]
impl crate::DefaultApps for Xdg {
    fn handlers(&self) -> Vec<AppEntry> {
        crate::desktop_entry::scan_handlers(&crate::desktop_entry::xdg_data_dirs())
    }

    fn defaults(&self) -> crate::Result<Defaults> {
        Ok(parse(&read(self.list()?)?))
    }

    fn set_defaults(&self, changes: &[(&str, Option<&str>)]) -> crate::Result<()> {
        let path = self.list()?;
        let text = read(path)?;
        let next = merge(&text, changes);
        if next != text {
            write(path, &next)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DefaultApps;

    const LIST: &str = "\
# kept
[Added Associations]
text/plain=gvim.desktop;

[Default Applications]
text/html=chromium.desktop;firefox.desktop;
image/png = feh.desktop
x-scheme-handler/http=chromium.desktop;

[Removed Associations]
text/html=links.desktop;
";

    fn app(id: &str, mime: &[&str]) -> AppEntry {
        AppEntry { id: id.into(), mime_types: mime.iter().map(|s| (*s).into()).collect(), ..AppEntry::default() }
    }

    fn category(id: &str) -> &'static Category {
        CATEGORIES.iter().find(|c| c.id == id).unwrap()
    }

    #[test]
    fn reads_only_the_default_group() {
        let d = parse(LIST);
        assert_eq!(d["text/html"], ["chromium.desktop", "firefox.desktop"]);
        assert_eq!(d["image/png"], ["feh.desktop"]);
        assert!(!d.contains_key("text/plain"));
        assert_eq!(category("browser").current(&d), Some("chromium.desktop"));
        assert_eq!(category("pdf").current(&d), None);
    }

    #[test]
    fn merge_changes_only_managed_keys() {
        let firefox = app("firefox.desktop", &["text/html", "x-scheme-handler/http", "x-scheme-handler/https"]);
        let out = merge(LIST, &category("browser").changes(Some(&firefox)));
        assert_eq!(
            out,
            "\
# kept
[Added Associations]
text/plain=gvim.desktop;

[Default Applications]
text/html=firefox.desktop;
image/png = feh.desktop
x-scheme-handler/http=firefox.desktop;
x-scheme-handler/https=firefox.desktop;

[Removed Associations]
text/html=links.desktop;
"
        );
        let back = merge(&out, &category("browser").changes(None));
        assert!(
            !back.contains("firefox") && back.contains("image/png = feh.desktop") && back.contains("links.desktop")
        );
    }

    #[test]
    fn merge_creates_the_group_and_drops_duplicates() {
        assert_eq!(
            merge("", &[("application/pdf", Some("zathura.desktop"))]),
            "[Default Applications]\napplication/pdf=zathura.desktop;\n"
        );
        assert_eq!(merge("", &[("application/pdf", None)]), "");
        assert_eq!(
            merge("[Added Associations]\na/b=x.desktop;", &[("a/b", Some("y.desktop"))]),
            "[Added Associations]\na/b=x.desktop;\n\n[Default Applications]\na/b=y.desktop;\n"
        );
        assert_eq!(
            merge("[Default Applications]\na/b=x.desktop\na/b=z.desktop\n", &[("a/b", Some("y.desktop"))]),
            "[Default Applications]\na/b=y.desktop;\n"
        );
    }

    #[test]
    fn apps_take_over_only_the_types_they_declare() {
        let apps = [app("feh.desktop", &["image/png", "image/jpeg"]), app("mpv.desktop", &["video/mp4"])];
        let images = category("images");
        assert_eq!(images.handlers(&apps).iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["feh.desktop"]);
        assert_eq!(
            images.changes(Some(&apps[0])),
            [("image/png", Some("feh.desktop")), ("image/jpeg", Some("feh.desktop"))]
        );
        assert_eq!(images.changes(None).len(), images.mime_types.len());
    }

    #[test]
    fn file_round_trip_keeps_foreign_sections() {
        let dir = std::env::temp_dir().join(format!("mojave-mimeapps-{}", std::process::id()));
        let xdg = Xdg { list: Some(dir.join("config/mimeapps.list")) };
        assert!(xdg.defaults().unwrap().is_empty());
        xdg.set_defaults(&[("application/pdf", Some("zathura.desktop"))]).unwrap();
        let path = xdg.list.clone().unwrap();
        fs::write(&path, format!("[Added Associations]\nx/y=a.desktop;\n\n{}", fs::read_to_string(&path).unwrap()))
            .unwrap();
        xdg.set_defaults(&[("application/pdf", Some("evince.desktop"))]).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            text,
            "[Added Associations]\nx/y=a.desktop;\n\n[Default Applications]\napplication/pdf=evince.desktop;\n"
        );
    }
}
