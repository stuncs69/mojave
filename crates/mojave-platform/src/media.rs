use std::path::{Path, PathBuf};

pub const MEDIA_ROOT: &str = "/media";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    pub path: PathBuf,
    pub label: String,
    pub device: Option<String>,
    pub fstype: Option<String>,
    pub mounted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub from: String,
    pub on: PathBuf,
    pub fstype: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    pub class: String,
    pub name: String,
    pub size: u64,
}

const REMOVABLE_DISKS: [&str; 4] = ["da", "cd", "mmcsd", "sdda"];

pub fn parse_conftxt(text: &str) -> Vec<Provider> {
    text.lines()
        .filter_map(|line| {
            let mut f = line.split_ascii_whitespace();
            f.next()?.parse::<u32>().ok()?;
            let (class, name) = (f.next()?, f.next()?);
            let size = f.next()?.parse().ok()?;
            Some(Provider { class: class.to_owned(), name: name.to_owned(), size })
        })
        .collect()
}

fn disk_of(provider: &str) -> &str {
    let letters = provider.find(|c: char| c.is_ascii_digit()).unwrap_or(provider.len());
    let digits = provider[letters..].find(|c: char| !c.is_ascii_digit()).map_or(provider.len(), |i| letters + i);
    &provider[..digits]
}

fn normalize(label: &str) -> String {
    label
        .split(|c: char| c.is_whitespace() || matches!(c, '_' | '+' | '/' | '-'))
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn size_label(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = 0;
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if value < 10.0 && unit > 0 { format!("{value:.1} {}", UNITS[unit]) } else { format!("{value:.0} {}", UNITS[unit]) }
}

pub fn volumes(
    root: &Path,
    keys: impl IntoIterator<Item = String>,
    mounts: &[Mount],
    providers: &[Provider],
) -> Vec<Volume> {
    let provider = |name: &str| providers.iter().find(|p| p.name == name);
    let any_removable = providers.iter().any(|p| {
        p.class == "DISK" && REMOVABLE_DISKS.contains(&disk_of(&p.name).trim_end_matches(|c: char| c.is_ascii_digit()))
    });
    let mut out: Vec<Volume> = keys
        .into_iter()
        .filter(|k| !k.starts_with('.'))
        .filter_map(|key| {
            let path = root.join(&key);
            let mount = mounts.iter().find(|m| m.on == path && m.fstype != "autofs");
            let named = provider(&key);
            let device = match mount {
                Some(m) => m.from.strip_prefix("/dev/").map(str::to_owned),
                None if named.is_some() => Some(key.clone()),
                None => None,
            };
            if mount.is_none() && named.is_none() {
                let wanted = normalize(&key);
                let labeled = providers
                    .iter()
                    .any(|p| p.class == "LABEL" && p.name.split_once('/').is_some_and(|(_, l)| normalize(l) == wanted));
                if !labeled && !any_removable {
                    return None;
                }
            }
            let label = match named {
                Some(p) => format!("{} volume", size_label(p.size)),
                None => key,
            };
            Some(Volume { path, label, device, fstype: mount.map(|m| m.fstype.clone()), mounted: mount.is_some() })
        })
        .collect();
    out.sort_by_cached_key(|v| v.label.to_lowercase());
    out
}

#[cfg(target_os = "freebsd")]
pub(crate) use autofs::Autofs;

#[cfg(target_os = "freebsd")]
mod autofs {
    use std::ffi::{CStr, OsStr};
    use std::fs;
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    use super::{MEDIA_ROOT, Mount, Volume, parse_conftxt, volumes};
    use crate::{Media, PlatformError, Result, cmd, sysctl};

    pub struct Autofs;

    fn text(raw: &[libc::c_char]) -> &[u8] {
        let bytes = unsafe { &*(raw as *const [libc::c_char] as *const [u8]) };
        CStr::from_bytes_until_nul(bytes).map_or(bytes, CStr::to_bytes)
    }

    fn mounts() -> Result<Vec<Mount>> {
        let n = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
        if n < 0 {
            return Err(io::Error::last_os_error().into());
        }
        let mut buf: Vec<libc::statfs> = Vec::with_capacity(n as usize + 8);
        let size = (buf.capacity() * size_of::<libc::statfs>()) as libc::c_long;
        let n = unsafe { libc::getfsstat(buf.as_mut_ptr(), size, libc::MNT_NOWAIT) };
        if n < 0 {
            return Err(io::Error::last_os_error().into());
        }
        unsafe { buf.set_len(n as usize) };
        Ok(buf
            .iter()
            .map(|s| Mount {
                from: String::from_utf8_lossy(text(&s.f_mntfromname)).into_owned(),
                on: PathBuf::from(OsStr::from_bytes(text(&s.f_mntonname))),
                fstype: String::from_utf8_lossy(text(&s.f_fstypename)).into_owned(),
            })
            .collect())
    }

    fn still_mounted(path: &Path) -> Result<bool> {
        Ok(mounts()?.iter().any(|m| m.on == path && m.fstype != "autofs"))
    }

    impl Media for Autofs {
        fn volumes(&self) -> Result<Vec<Volume>> {
            let root = Path::new(MEDIA_ROOT);
            let keys: Vec<String> = match fs::read_dir(root) {
                Ok(dir) => dir.flatten().filter_map(|e| e.file_name().into_string().ok()).collect(),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
                Err(e) => return Err(e.into()),
            };
            let providers = sysctl::string("kern.geom.conftxt").map(|t| parse_conftxt(&t)).unwrap_or_default();
            Ok(volumes(root, keys, &mounts()?, &providers))
        }

        fn eject(&self, volume: &Volume) -> Result<()> {
            if !still_mounted(&volume.path)? {
                return Ok(());
            }
            cmd::output("doas", &["-n", "automount", "-u"]).map_err(|e| {
                PlatformError::Command(format!(
                    "unmounting needs the doas rule “permit nopass :wheel cmd automount args -u” ({e}). \
                     Run `mojavectl doctor` to check the setup."
                ))
            })?;
            if still_mounted(&volume.path)? {
                return Err(PlatformError::Command(
                    "it is in use. Close the files and terminals using it, then eject again.".into(),
                ));
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFTXT: &str = "\
0 DISK nvd0 512110190592 512 hd 0 sc 0
1 PART nvd0p2 503316480000 512 i 2 o 272629760 ty freebsd-zfs xs GPT xt 516e7cba-6ecf-11d6-8ff8-00022d09712b
1 PART nvd0p1 272629760 512 i 1 o 20480 ty efi xs GPT xt c12a7328-f81f-11d2-ba4b-00a0c93ec93b
0 DISK da0 15938355200 512 hd 255 sc 63
1 PART da0s1 15938322432 512 i 1 o 32768 ty fat32lba xs MBR xt 12
2 LABEL msdosfs/MY_STICK 15938322432 512 i 0 o 0
0 DISK da1 31914983424 512 hd 255 sc 63
1 PART da1p1 31914934272 512 i 1 o 20480 ty ms-basic-data xs GPT xt ebd0a0a2-b9e5-4433-87c0-68b6b72699c7
";

    fn mount(from: &str, on: &str, fstype: &str) -> Mount {
        Mount { from: from.into(), on: on.into(), fstype: fstype.into() }
    }

    fn keys(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).into()).collect()
    }

    #[test]
    fn parses_geom_conftxt() {
        let p = parse_conftxt(CONFTXT);
        assert_eq!(p.len(), 8);
        assert_eq!(p[5], Provider { class: "LABEL".into(), name: "msdosfs/MY_STICK".into(), size: 15938322432 });
        assert!(parse_conftxt("garbage\n\n0 DISK").is_empty());
    }

    #[test]
    fn names_and_mount_state() {
        let mounts = [
            mount("map -media", "/media", "autofs"),
            mount("/dev/da0s1", "/media/MY STICK", "msdosfs"),
            mount("zroot/home", "/home", "zfs"),
        ];
        let v = volumes(Path::new("/media"), keys(&["MY STICK", "da1p1", ".snap"]), &mounts, &parse_conftxt(CONFTXT));
        assert_eq!(
            v,
            [
                Volume {
                    path: "/media/da1p1".into(),
                    label: "32 GB volume".into(),
                    device: Some("da1p1".into()),
                    fstype: None,
                    mounted: false,
                },
                Volume {
                    path: "/media/MY STICK".into(),
                    label: "MY STICK".into(),
                    device: Some("da0s1".into()),
                    fstype: Some("msdosfs".into()),
                    mounted: true,
                },
            ]
        );
    }

    #[test]
    fn keys_of_pulled_devices_are_dropped() {
        let internal = parse_conftxt(&CONFTXT.lines().take(3).collect::<Vec<_>>().join("\n"));
        assert!(volumes(Path::new("/media"), keys(&["MY_STICK", "da1p1"]), &[], &internal).is_empty());

        let all = parse_conftxt(CONFTXT);
        let v = volumes(Path::new("/media"), keys(&["MY-STICK"]), &[], &[all[0].clone(), all[5].clone()]);
        assert_eq!(v.len(), 1);
        assert!(!v[0].mounted && v[0].device.is_none());
    }

    #[test]
    fn disks_and_sizes() {
        assert_eq!(disk_of("da0p1"), "da0");
        assert_eq!(disk_of("mmcsd0s1a"), "mmcsd0");
        assert_eq!(disk_of("cd0"), "cd0");
        assert_eq!(size_label(15938322432), "16 GB");
        assert_eq!(size_label(7_340_032_000), "7.3 GB");
        assert_eq!(size_label(700_000_000), "700 MB");
    }
}
