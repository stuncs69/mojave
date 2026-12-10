use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, chown, fchown};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mojave_core::profile::{LoginProfile, LoginWallpaper, MAX_PROFILE_BYTES, profile_file, wallpaper_file};

pub const MAX_PNG_SIDE: u32 = 8192;
pub const DIR_MODE: u32 = 0o750;
pub const FILE_MODE: u32 = 0o640;
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
const IHDR_END: usize = 33;
const BURST: u64 = 4;
const REFILL: Duration = Duration::from_secs(1);

pub fn check_png(bytes: &[u8]) -> Result<(u32, u32), &'static str> {
    if bytes.len() < IHDR_END || bytes[..8] != PNG_SIGNATURE {
        return Err("not a PNG image");
    }
    if bytes[8..12] != [0, 0, 0, 13] || &bytes[12..16] != b"IHDR" {
        return Err("the PNG header is damaged");
    }
    let side = |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let (width, height) = (side(16), side(20));
    if width == 0 || height == 0 || width > MAX_PNG_SIDE || height > MAX_PNG_SIDE {
        return Err("the PNG is empty or larger than 8192 pixels on a side");
    }
    Ok((width, height))
}

pub struct PublishLimiter {
    spent: u64,
    last: Option<Instant>,
}

impl PublishLimiter {
    pub fn new() -> Self {
        PublishLimiter { spent: 0, last: None }
    }

    pub fn allow(&mut self, now: Instant) -> bool {
        if let Some(last) = self.last {
            let refilled = now.saturating_duration_since(last).as_millis() / REFILL.as_millis();
            self.spent = self.spent.saturating_sub(u64::try_from(refilled).unwrap_or(u64::MAX));
            if refilled > 0 {
                self.last = Some(last + REFILL * u32::try_from(refilled).unwrap_or(u32::MAX));
            }
        }
        if self.spent >= BURST {
            return false;
        }
        self.spent += 1;
        self.last.get_or_insert(now);
        true
    }
}

impl Default for PublishLimiter {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    owner: Option<(u32, u32)>,
}

fn temp_name(name: &str) -> String {
    format!(".{name}.tmp")
}

impl Store {
    pub fn new(dir: PathBuf, owner: Option<(u32, u32)>) -> Self {
        Store { dir, owner }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn prepare(&self) -> io::Result<()> {
        if let Some(parent) = self.dir.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::DirBuilder::new().recursive(true).mode(0o755).create(parent)?;
        }
        match fs::symlink_metadata(&self.dir) {
            Ok(meta) if meta.is_dir() => {}
            Ok(meta) if meta.is_file() || meta.file_type().is_symlink() => fs::remove_file(&self.dir)?,
            Ok(_) => fs::remove_dir_all(&self.dir)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        match fs::DirBuilder::new().mode(DIR_MODE).create(&self.dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        let meta = fs::symlink_metadata(&self.dir)?;
        if !meta.is_dir() {
            return Err(io::Error::other(format!("{} is not a directory", self.dir.display())));
        }
        if let Some((uid, gid)) = self.owner
            && (meta.uid() != uid || meta.gid() != gid)
        {
            chown(&self.dir, Some(uid), Some(gid))?;
        }
        if meta.mode() & 0o7777 != DIR_MODE {
            fs::set_permissions(&self.dir, fs::Permissions::from_mode(DIR_MODE))?;
        }
        Ok(())
    }

    fn open_temp(&self, name: &str) -> io::Result<(File, PathBuf)> {
        let path = self.dir.join(temp_name(name));
        let open = || {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(FILE_MODE)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(&path)
        };
        match open() {
            Ok(file) => Ok((file, path)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                fs::remove_file(&path)?;
                Ok((open()?, path))
            }
            Err(e) => Err(e),
        }
    }

    fn write(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let (mut file, temp) = self.open_temp(name)?;
        let result = (|| {
            if let Some((uid, gid)) = self.owner {
                fchown(&file, Some(uid), Some(gid))?;
            }
            file.set_permissions(fs::Permissions::from_mode(FILE_MODE))?;
            file.write_all(bytes)?;
            file.sync_all()?;
            fs::rename(&temp, self.dir.join(name))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
            return result;
        }
        File::open(&self.dir).and_then(|d| d.sync_all())
    }

    pub fn store_profile(&self, uid: u32, profile: LoginProfile) -> io::Result<()> {
        let profile = profile.validated();
        let text = profile.to_toml();
        if text.len() > MAX_PROFILE_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "login profile too large"));
        }
        self.write(&profile_file(uid), text.as_bytes())?;
        if matches!(profile.wallpaper, LoginWallpaper::Scene(_)) {
            match fs::remove_file(self.dir.join(wallpaper_file(uid))) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn store_wallpaper(&self, uid: u32, png: &[u8]) -> io::Result<()> {
        check_png(png).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        self.write(&wallpaper_file(uid), png)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mojave-profiles-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn me() -> (u32, u32) {
        unsafe { (libc::getuid(), libc::getgid()) }
    }

    fn store(root: &Path) -> Store {
        let s = Store::new(root.join("var/db/mojave/profiles"), Some(me()));
        s.prepare().unwrap();
        s
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut v = PNG_SIGNATURE.to_vec();
        v.extend_from_slice(&13u32.to_be_bytes());
        v.extend_from_slice(b"IHDR");
        v.extend_from_slice(&width.to_be_bytes());
        v.extend_from_slice(&height.to_be_bytes());
        v.extend_from_slice(&[8, 6, 0, 0, 0]);
        v.extend_from_slice(&[0; 4]);
        v
    }

    fn dusk() -> LoginProfile {
        LoginProfile { style: mojave_core::UiStyle::Console, ..LoginProfile::default() }
    }

    #[test]
    fn profile_is_written_atomically_with_restricted_permissions_and_replaced() {
        let root = scratch("write");
        let s = store(&root);
        assert_eq!(fs::metadata(s.dir()).unwrap().mode() & 0o7777, DIR_MODE);
        s.store_profile(1001, dusk()).unwrap();
        let path = s.dir().join("1001.toml");
        let meta = fs::metadata(&path).unwrap();
        assert_eq!(meta.mode() & 0o7777, FILE_MODE);
        assert_eq!((meta.uid(), meta.gid()), me());
        assert_eq!(LoginProfile::parse(&fs::read_to_string(&path).unwrap()).unwrap(), dusk());

        let mut next = dusk();
        next.style = mojave_core::UiStyle::Soft;
        s.store_profile(1001, next.clone()).unwrap();
        assert_eq!(LoginProfile::parse(&fs::read_to_string(&path).unwrap()).unwrap(), next);
        let names: Vec<_> = fs::read_dir(s.dir()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 1, "no temporary files are left behind: {names:?}");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_file_name_comes_from_the_uid_only() {
        let root = scratch("name");
        let s = store(&root);
        let mut p = dusk();
        p.outputs.clear();
        s.store_profile(7, p).unwrap();
        s.store_wallpaper(7, &png(64, 64)).unwrap();
        let mut names: Vec<_> =
            fs::read_dir(s.dir()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["7.png", "7.toml"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn symlinks_are_never_followed() {
        let root = scratch("links");
        let s = store(&root);
        let victim = root.join("victim");
        fs::write(&victim, "keep").unwrap();
        symlink(&victim, s.dir().join(".1001.toml.tmp")).unwrap();
        s.store_profile(1001, dusk()).unwrap();
        assert_eq!(fs::read_to_string(&victim).unwrap(), "keep");
        assert!(!fs::symlink_metadata(s.dir().join("1001.toml")).unwrap().file_type().is_symlink());

        symlink(&victim, s.dir().join("1002.toml")).unwrap();
        s.store_profile(1002, dusk()).unwrap();
        assert_eq!(fs::read_to_string(&victim).unwrap(), "keep");
        assert!(fs::symlink_metadata(s.dir().join("1002.toml")).unwrap().is_file());

        let real = root.join("elsewhere");
        fs::create_dir_all(&real).unwrap();
        let dir = s.dir().to_owned();
        fs::remove_dir_all(&dir).unwrap();
        symlink(&real, &dir).unwrap();
        s.prepare().unwrap();
        assert!(fs::symlink_metadata(&dir).unwrap().is_dir());
        s.store_profile(5, dusk()).unwrap();
        assert!(fs::read_dir(&real).unwrap().next().is_none(), "the link target stays untouched");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn prepare_repairs_a_loose_directory_and_creates_parents() {
        let root = scratch("repair");
        let s = Store::new(root.join("a/b/profiles"), Some(me()));
        s.prepare().unwrap();
        assert_eq!(fs::metadata(root.join("a/b")).unwrap().mode() & 0o7777, 0o755);
        fs::set_permissions(s.dir(), fs::Permissions::from_mode(0o777)).unwrap();
        s.prepare().unwrap();
        assert_eq!(fs::metadata(s.dir()).unwrap().mode() & 0o7777, DIR_MODE);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_scene_profile_removes_the_published_picture() {
        let root = scratch("scene");
        let s = store(&root);
        s.store_wallpaper(9, &png(10, 10)).unwrap();
        let mut image = dusk();
        image.wallpaper = LoginWallpaper::Image;
        s.store_profile(9, image).unwrap();
        assert!(s.dir().join("9.png").exists());
        s.store_profile(9, dusk()).unwrap();
        assert!(!s.dir().join("9.png").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn hostile_profiles_are_sanitised_before_they_hit_the_disk() {
        let root = scratch("sanitise");
        let s = store(&root);
        let mut p = dusk();
        p.ui_font = "x\"; } body { background: url(file:///etc/passwd)".into();
        p.fps = 9999;
        s.store_profile(3, p).unwrap();
        let stored = LoginProfile::parse(&fs::read_to_string(s.dir().join("3.toml")).unwrap()).unwrap();
        assert_eq!(stored.ui_font, mojave_core::config::DEFAULT_UI_FONT);
        assert_eq!(stored.fps, mojave_core::wallpaper::MAX_FPS);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn png_headers_are_checked_without_decoding() {
        assert_eq!(check_png(&png(2560, 1600)), Ok((2560, 1600)));
        assert_eq!(check_png(&png(8192, 8192)), Ok((8192, 8192)));
        assert!(check_png(&png(8193, 100)).is_err());
        assert!(check_png(&png(100, 8193)).is_err());
        assert!(check_png(&png(0, 100)).is_err());
        assert!(check_png(&png(u32::MAX, u32::MAX)).is_err());
        assert!(check_png(b"").is_err());
        assert!(check_png(&png(1, 1)[..20]).is_err());
        assert!(check_png(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;;;;;;;;;;;;;;;;;;;;;;;;;;;;;;").is_err());
        let mut bad = png(10, 10);
        bad[12..16].copy_from_slice(b"IDAT");
        assert!(check_png(&bad).is_err());
    }

    #[test]
    fn garbage_wallpapers_are_refused_and_nothing_is_stored() {
        let root = scratch("garbage");
        let s = store(&root);
        let err = s.store_wallpaper(4, b"<html>not an image at all, really not an image</html>").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(!s.dir().join("4.png").exists());
        assert!(s.store_wallpaper(4, &png(9000, 10)).is_err());
        assert!(fs::read_dir(s.dir()).unwrap().next().is_none());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn publishes_are_rate_limited_with_a_small_burst() {
        let t0 = Instant::now();
        let mut l = PublishLimiter::new();
        let burst: Vec<bool> = (0..6).map(|_| l.allow(t0)).collect();
        assert_eq!(burst, [true, true, true, true, false, false]);
        assert!(!l.allow(t0 + Duration::from_millis(900)));
        assert!(l.allow(t0 + Duration::from_millis(1000)));
        assert!(!l.allow(t0 + Duration::from_millis(1100)));
        assert!(l.allow(t0 + Duration::from_secs(10)));
        assert!(l.allow(t0 + Duration::from_secs(10)));
    }
}
