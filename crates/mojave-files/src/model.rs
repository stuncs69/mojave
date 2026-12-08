use std::cell::Cell;
use std::cmp::Ordering;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use gtk::{gio, glib};
use mojave_ui::{Icon, format};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Count {
    Unknown,
    Loading,
    Items(u32),
    Unreadable,
}

pub struct Entry {
    pub name: OsString,
    pub display: String,
    pub key: String,
    pub is_dir: bool,
    pub hidden: bool,
    pub size: u64,
    pub modified: Option<i64>,
    pub icon: Icon,
    pub kind: String,
    pub count: Cell<Count>,
}

impl Entry {
    pub fn new(name: OsString, display: String, is_dir: bool, hidden: bool, size: u64, modified: Option<i64>) -> Self {
        let (icon, kind) = classify(&display, is_dir);
        let key = display.to_lowercase();
        Self { name, display, key, is_dir, hidden, size, modified, icon, kind, count: Cell::new(Count::Unknown) }
    }

    pub fn from_info(info: &gio::FileInfo) -> Self {
        let modified = info.has_attribute("time::modified").then(|| info.attribute_uint64("time::modified") as i64);
        Self::new(
            info.name().into_os_string(),
            info.display_name().into(),
            info.file_type() == gio::FileType::Directory,
            info.is_hidden(),
            info.size().max(0) as u64,
            modified,
        )
    }
}

const IMAGE: &[&str] =
    &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "tif", "tiff", "ico", "heic", "avif", "xpm", "ppm", "pgm"];
const DOCUMENT: &[&str] = &[
    "pdf", "txt", "md", "rst", "org", "doc", "docx", "odt", "rtf", "epub", "tex", "csv", "tsv", "xls", "xlsx", "ods",
    "ppt", "pptx", "odp", "html", "htm", "log",
];

fn extension(name: &str) -> Option<&str> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty() && !ext.is_empty()).then_some(ext)
}

pub fn classify(name: &str, is_dir: bool) -> (Icon, String) {
    if is_dir {
        return (Icon::Folder, "Folder".into());
    }
    let Some(ext) = extension(name) else { return (Icon::File, "File".into()) };
    let lower = ext.to_ascii_lowercase();
    let upper = ext.to_ascii_uppercase();
    if IMAGE.contains(&lower.as_str()) {
        (Icon::Image, format!("{upper} image"))
    } else if DOCUMENT.contains(&lower.as_str()) {
        (Icon::Document, format!("{upper} document"))
    } else {
        (Icon::File, format!("{upper} file"))
    }
}

pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        digits.push(c);
                    }
                    digits
                };
                let (da, db) = (take(&mut a), take(&mut b));
                let (ta, tb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb)).then_with(|| da.len().cmp(&db.len()));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                a.next();
                b.next();
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Name,
    Size,
    Modified,
    Kind,
}

fn by_name(a: &Entry, b: &Entry) -> Ordering {
    natural_cmp(&a.key, &b.key).then_with(|| a.display.cmp(&b.display))
}

pub fn compare(a: &Entry, b: &Entry, column: Column) -> Ordering {
    let primary = match column {
        Column::Name => Ordering::Equal,
        Column::Size => match (a.is_dir, b.is_dir) {
            (false, false) => a.size.cmp(&b.size),
            _ => match (a.count.get(), b.count.get()) {
                (Count::Items(x), Count::Items(y)) => x.cmp(&y),
                _ => Ordering::Equal,
            },
        },
        Column::Modified => a.modified.cmp(&b.modified),
        Column::Kind => a.kind.cmp(&b.kind),
    };
    primary.then_with(|| by_name(a, b))
}

pub fn dirs_first(a: &Entry, b: &Entry) -> Ordering {
    b.is_dir.cmp(&a.is_dir)
}

pub fn size_text(e: &Entry) -> String {
    if !e.is_dir {
        return format::bytes(e.size);
    }
    match e.count.get() {
        Count::Items(1) => "1 item".into(),
        Count::Items(n) => format!("{n} items"),
        Count::Unreadable => "—".into(),
        Count::Unknown | Count::Loading => String::new(),
    }
}

pub fn stamp(secs: Option<i64>, tz: &glib::TimeZone) -> String {
    secs.and_then(|s| glib::DateTime::from_unix_utc(s).ok())
        .and_then(|d| d.to_timezone(tz).ok())
        .and_then(|d| d.format("%Y-%m-%d %H:%M").ok())
        .map_or_else(|| "—".into(), Into::into)
}

pub fn crumbs(path: &Path, home: &Path) -> Vec<(String, PathBuf)> {
    let (first, rest) = match path.strip_prefix(home) {
        Ok(rest) if home != Path::new("/") => (("~".to_string(), home.to_path_buf()), rest),
        _ => (("/".to_string(), PathBuf::from("/")), path.strip_prefix("/").unwrap_or(path)),
    };
    let mut acc = first.1.clone();
    let mut out = vec![first];
    for c in rest.components() {
        if let Component::Normal(s) = c {
            acc.push(s);
            out.push((s.to_string_lossy().into_owned(), acc.clone()));
        }
    }
    out
}

pub fn resolve(input: &str, cwd: &Path, home: &Path) -> PathBuf {
    let input = input.trim();
    let raw = if input == "~" {
        home.to_path_buf()
    } else if let Some(rest) = input.strip_prefix("~/") {
        home.join(rest)
    } else {
        cwd.join(input)
    };
    let mut out = PathBuf::from("/");
    for c in raw.components() {
        match c {
            Component::Normal(s) => out.push(s),
            Component::ParentDir => {
                out.pop();
            }
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    out
}

pub fn validate_name(name: &str) -> Result<&str, &'static str> {
    let name = name.trim();
    if name.is_empty() {
        Err("Enter a name.")
    } else if name == "." || name == ".." {
        Err("“.” and “..” are reserved.")
    } else if name.contains('/') {
        Err("Names can't contain “/”.")
    } else if name.contains('\0') {
        Err("Names can't contain NUL.")
    } else {
        Ok(name)
    }
}

pub fn unique_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.into();
    }
    (2..).map(|n| format!("{base} {n}")).find(|n| !taken(n)).expect("unbounded")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: u64, modified: i64) -> Entry {
        Entry::new(name.into(), name.into(), false, name.starts_with('.'), size, Some(modified))
    }

    fn dir(name: &str) -> Entry {
        Entry::new(name.into(), name.into(), true, false, 0, None)
    }

    fn sorted(mut v: Vec<Entry>, column: Column) -> Vec<String> {
        v.sort_by(|a, b| dirs_first(a, b).then_with(|| compare(a, b, column)));
        v.into_iter().map(|e| e.display).collect()
    }

    #[test]
    fn natural_order() {
        assert_eq!(natural_cmp("file2", "file10"), Ordering::Less);
        assert_eq!(natural_cmp("File10", "file9"), Ordering::Greater);
        assert_eq!(natural_cmp("a", "B"), Ordering::Less);
        assert_eq!(natural_cmp("x01", "x1"), Ordering::Greater);
        assert_eq!(natural_cmp("abc", "abcd"), Ordering::Less);
    }

    #[test]
    fn folders_first_then_column() {
        let v =
            || vec![file("b10.txt", 5, 30), dir("Zeta"), file("b9.txt", 50, 10), dir("alpha"), file("A.png", 1, 20)];
        assert_eq!(sorted(v(), Column::Name), ["alpha", "Zeta", "A.png", "b9.txt", "b10.txt"]);
        assert_eq!(sorted(v(), Column::Size), ["alpha", "Zeta", "A.png", "b10.txt", "b9.txt"]);
        assert_eq!(sorted(v(), Column::Modified), ["alpha", "Zeta", "b9.txt", "A.png", "b10.txt"]);
        assert_eq!(sorted(v(), Column::Kind), ["alpha", "Zeta", "A.png", "b9.txt", "b10.txt"]);
    }

    #[test]
    fn folder_sizes_sort_by_count() {
        let (a, b) = (dir("a"), dir("b"));
        a.count.set(Count::Items(9));
        b.count.set(Count::Items(2));
        assert_eq!(compare(&a, &b, Column::Size), Ordering::Greater);
        b.count.set(Count::Unreadable);
        assert_eq!(compare(&a, &b, Column::Size), Ordering::Less);
    }

    #[test]
    fn kinds() {
        assert_eq!(classify("photo.JPG", false), (Icon::Image, "JPG image".into()));
        assert_eq!(classify("paper.pdf", false), (Icon::Document, "PDF document".into()));
        assert_eq!(classify("Cargo.toml", false), (Icon::File, "TOML file".into()));
        assert_eq!(classify(".profile", false), (Icon::File, "File".into()));
        assert_eq!(classify("Makefile", false), (Icon::File, "File".into()));
        assert_eq!(classify("photos.d", true), (Icon::Folder, "Folder".into()));
    }

    #[test]
    fn sizes() {
        let d = dir("d");
        assert_eq!(size_text(&d), "");
        d.count.set(Count::Items(1));
        assert_eq!(size_text(&d), "1 item");
        d.count.set(Count::Items(12));
        assert_eq!(size_text(&d), "12 items");
        d.count.set(Count::Unreadable);
        assert_eq!(size_text(&d), "—");
        assert_eq!(size_text(&file("f", 2048, 0)), "2.00 KiB");
        assert_eq!(size_text(&file("f", 0, 0)), "0 B");
    }

    #[test]
    fn dates() {
        let utc = glib::TimeZone::utc();
        assert_eq!(stamp(Some(0), &utc), "1970-01-01 00:00");
        assert_eq!(stamp(Some(1_733_660_100), &utc), "2024-12-08 12:15");
        assert_eq!(stamp(Some(1_733_660_100), &glib::TimeZone::from_offset(-5 * 3600)), "2024-12-08 07:15");
        assert_eq!(stamp(None, &utc), "—");
    }

    #[test]
    fn breadcrumbs() {
        let home = Path::new("/home/tim");
        let names = |p: &str| crumbs(Path::new(p), home).into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        assert_eq!(names("/usr/local/bin"), ["/", "usr", "local", "bin"]);
        assert_eq!(names("/"), ["/"]);
        assert_eq!(names("/home/tim"), ["~"]);
        assert_eq!(names("/home/timothy"), ["/", "home", "timothy"]);
        let c = crumbs(Path::new("/home/tim/Documents/notes"), home);
        assert_eq!(c.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["~", "Documents", "notes"]);
        assert_eq!(c[1].1, Path::new("/home/tim/Documents"));
        assert_eq!(c[2].1, Path::new("/home/tim/Documents/notes"));
        assert_eq!(crumbs(Path::new("/x"), Path::new("/"))[1].1, Path::new("/x"));
    }

    #[test]
    fn typed_paths() {
        let (cwd, home) = (Path::new("/usr/local"), Path::new("/home/tim"));
        assert_eq!(resolve("~", cwd, home), home);
        assert_eq!(resolve(" ~/src ", cwd, home), Path::new("/home/tim/src"));
        assert_eq!(resolve("bin", cwd, home), Path::new("/usr/local/bin"));
        assert_eq!(resolve("../share/./man", cwd, home), Path::new("/usr/share/man"));
        assert_eq!(resolve("/etc/", cwd, home), Path::new("/etc"));
        assert_eq!(resolve("/../..", cwd, home), Path::new("/"));
    }

    #[test]
    fn names() {
        assert_eq!(validate_name("  notes  "), Ok("notes"));
        assert!(validate_name("").is_err());
        assert!(validate_name("..").is_err());
        assert!(validate_name("a/b").is_err());
        let taken = ["New folder", "New folder 2"];
        assert_eq!(unique_name("New folder", |n| taken.contains(&n)), "New folder 3");
        assert_eq!(unique_name("Other", |n| taken.contains(&n)), "Other");
    }
}
