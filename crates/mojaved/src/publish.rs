use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use mojave_core::Config;
use mojave_core::profile::LoginProfile;
use mojave_core::unlock::{self, MAX_WALLPAPER, SOCKET_ENV, UnlockResponse};
use mojave_core::wallpaper::WallpaperSource;
use mojave_theme::library::{self, Library, Picture};

use crate::daemon::Daemon;

const TICK: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(30);
const TIMEOUT: Duration = Duration::from_secs(20);
pub const MAX_WIDTH: u32 = 2560;
pub const MAX_HEIGHT: u32 = 1600;

pub trait Sink {
    fn profile(&mut self, profile: &LoginProfile) -> Result<(), String>;
    fn wallpaper(&mut self, png: &[u8]) -> Result<(), String>;
}

struct Socket(PathBuf);

fn accepted(response: io::Result<UnlockResponse>) -> Result<(), String> {
    match response {
        Ok(UnlockResponse::Success) => Ok(()),
        Ok(UnlockResponse::Error { message }) => Err(message),
        Ok(other) => Err(format!("unexpected answer {other:?}")),
        Err(e) => Err(e.to_string()),
    }
}

impl Sink for Socket {
    fn profile(&mut self, profile: &LoginProfile) -> Result<(), String> {
        accepted(unlock::publish_profile(&self.0, profile, TIMEOUT))
    }

    fn wallpaper(&mut self, png: &[u8]) -> Result<(), String> {
        accepted(unlock::publish_wallpaper(&self.0, png, TIMEOUT))
    }
}

pub fn fit_within(picture: &Picture, max_width: u32, max_height: u32) -> Option<Picture> {
    let (sw, sh) = (u64::from(picture.width), u64::from(picture.height));
    if sw == 0 || sh == 0 || (sw <= u64::from(max_width) && sh <= u64::from(max_height)) {
        return None;
    }
    let (dw, dh) = if sw * u64::from(max_height) > sh * u64::from(max_width) {
        (u64::from(max_width), (sh * u64::from(max_width)).div_ceil(sw).max(1))
    } else {
        ((sw * u64::from(max_height)).div_ceil(sh).max(1), u64::from(max_height))
    };
    let mut rgba = Vec::with_capacity((dw * dh * 4) as usize);
    for y in 0..dh {
        let (y0, y1) = (y * sh / dh, ((y + 1) * sh / dh).max(y * sh / dh + 1));
        for x in 0..dw {
            let (x0, x1) = (x * sw / dw, ((x + 1) * sw / dw).max(x * sw / dw + 1));
            let mut sum = [0u64; 4];
            for sy in y0..y1 {
                let row = (sy * sw) as usize * 4;
                for sx in x0..x1 {
                    let at = row + sx as usize * 4;
                    for (s, v) in sum.iter_mut().zip(&picture.rgba[at..at + 4]) {
                        *s += u64::from(*v);
                    }
                }
            }
            let n = (y1 - y0) * (x1 - x0);
            rgba.extend(sum.iter().map(|s| ((s + n / 2) / n) as u8));
        }
    }
    Some(Picture { width: dw as u32, height: dh as u32, rgba })
}

pub fn prepare_png(path: &Path) -> Result<Vec<u8>, String> {
    let picture = library::decode(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let png = match fit_within(&picture, MAX_WIDTH, MAX_HEIGHT) {
        Some(small) => library::encode_png(&small),
        None => library::encode_png(&picture),
    }
    .map_err(|e| e.to_string())?;
    if png.len() > MAX_WALLPAPER {
        return Err(format!("the login wallpaper is {} bytes; the limit is {MAX_WALLPAPER}", png.len()));
    }
    Ok(png)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ImageKey {
    path: PathBuf,
    stamp: Option<(SystemTime, u64)>,
}

impl ImageKey {
    fn of(path: PathBuf) -> Self {
        let stamp = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok().map(|t| (t, m.len())));
        ImageKey { path, stamp }
    }
}

fn image_key(config: &Config) -> Option<ImageKey> {
    if !config.wallpaper.login_screen {
        return None;
    }
    match &config.wallpaper.source {
        WallpaperSource::Scene(_) => None,
        WallpaperSource::Imported(id) => Library::open_default().get(id).map(|i| ImageKey::of(i.path)),
        WallpaperSource::File(path) => Some(ImageKey::of(path.clone())),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Fingerprint {
    profile: String,
    image: Option<ImageKey>,
}

impl Fingerprint {
    fn of(config: &Config) -> Self {
        Fingerprint { profile: LoginProfile::from_config(config, true).to_toml(), image: image_key(config) }
    }
}

#[derive(Default)]
pub struct Publisher {
    image: Option<ImageKey>,
    profile: Option<String>,
}

impl Publisher {
    pub fn sync(
        &mut self,
        config: &Config,
        sink: &mut impl Sink,
        prepare: impl FnOnce(&Path) -> Result<Vec<u8>, String>,
    ) -> Result<(), String> {
        let mut failure = None;
        let image_published = match image_key(config) {
            None => {
                self.image = None;
                false
            }
            Some(key) if self.image.as_ref() == Some(&key) => true,
            Some(key) => match prepare(&key.path).and_then(|png| sink.wallpaper(&png)) {
                Ok(()) => {
                    self.image = Some(key);
                    true
                }
                Err(e) => {
                    self.image = None;
                    failure = Some(e);
                    false
                }
            },
        };
        let profile = LoginProfile::from_config(config, image_published);
        let text = profile.to_toml();
        if self.profile.as_deref() != Some(text.as_str()) {
            match sink.profile(&profile) {
                Ok(()) => self.profile = Some(text),
                Err(e) => failure = failure.or(Some(e)),
            }
        }
        failure.map_or(Ok(()), Err)
    }
}

pub async fn task(daemon: Arc<Daemon>) {
    let Some(socket) = std::env::var_os(SOCKET_ENV).filter(|p| !p.is_empty()).map(PathBuf::from) else { return };
    let mut publisher = Publisher::default();
    let (mut pending, mut done, mut retry_at, mut reported): (Option<Fingerprint>, Option<Fingerprint>, _, _) =
        (None, None, None::<Instant>, None::<String>);
    let mut first = true;
    loop {
        let config = daemon.lock().config.clone();
        let current = Fingerprint::of(&config);
        let settled = first || pending.as_ref() == Some(&current);
        let due = done.as_ref() != Some(&current) && settled && retry_at.is_none_or(|t| Instant::now() >= t);
        pending = Some(current.clone());
        if due {
            first = false;
            let path = socket.clone();
            let run = tokio::task::spawn_blocking(move || {
                let result = publisher.sync(&config, &mut Socket(path), prepare_png);
                (publisher, result)
            })
            .await;
            let result = match run {
                Ok((p, result)) => {
                    publisher = p;
                    result
                }
                Err(e) => {
                    publisher = Publisher::default();
                    Err(e.to_string())
                }
            };
            match result {
                Ok(()) => {
                    done = Some(current);
                    retry_at = None;
                    reported = None;
                }
                Err(e) => {
                    retry_at = Some(Instant::now() + RETRY);
                    if reported.as_deref() != Some(e.as_str()) {
                        eprintln!("mojaved: publishing the login appearance: {e}");
                        reported = Some(e);
                    }
                }
            }
        }
        tokio::time::sleep(TICK).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mojave_core::UiStyle;
    use mojave_core::profile::LoginWallpaper;
    use mojave_core::wallpaper::SceneId;

    #[derive(Default)]
    struct Recorder {
        events: Vec<String>,
        profiles: Vec<LoginProfile>,
        fail_wallpaper: bool,
    }

    impl Sink for Recorder {
        fn profile(&mut self, profile: &LoginProfile) -> Result<(), String> {
            self.events.push("profile".into());
            self.profiles.push(profile.clone());
            Ok(())
        }

        fn wallpaper(&mut self, png: &[u8]) -> Result<(), String> {
            if self.fail_wallpaper {
                return Err("refused".into());
            }
            self.events.push(format!("wallpaper:{}", png.len()));
            Ok(())
        }
    }

    fn picture(width: u32, height: u32, px: impl Fn(u32, u32) -> [u8; 4]) -> Picture {
        let mut rgba = Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgba.extend(px(x, y));
            }
        }
        Picture { width, height, rgba }
    }

    #[test]
    fn small_pictures_are_left_alone_and_large_ones_keep_their_aspect() {
        assert!(fit_within(&picture(2560, 1600, |_, _| [1; 4]), MAX_WIDTH, MAX_HEIGHT).is_none());
        let wide = fit_within(&picture(5120, 1280, |_, _| [9, 8, 7, 255]), MAX_WIDTH, MAX_HEIGHT).unwrap();
        assert_eq!((wide.width, wide.height), (2560, 640));
        assert!(wide.rgba.chunks(4).all(|p| p == [9, 8, 7, 255]), "no tint");
        let tall = fit_within(&picture(1000, 4000, |_, _| [0; 4]), MAX_WIDTH, MAX_HEIGHT).unwrap();
        assert_eq!((tall.width, tall.height), (400, 1600));
        assert_eq!(tall.rgba.len(), 400 * 1600 * 4);
    }

    #[test]
    fn downscaling_averages_the_source_pixels() {
        let checker = picture(4, 2, |x, _| if x % 2 == 0 { [0, 0, 0, 255] } else { [200, 100, 50, 255] });
        let small = fit_within(&checker, 2, 2).unwrap();
        assert_eq!((small.width, small.height), (2, 1));
        assert_eq!(small.rgba, [100, 50, 25, 255, 100, 50, 25, 255]);
    }

    fn scene_config(style: UiStyle) -> Config {
        let mut c = Config::default();
        c.apply_style(style);
        c.wallpaper.source = WallpaperSource::Scene(SceneId::HarbourNeonSkyline);
        c
    }

    #[test]
    fn profiles_are_only_published_when_they_change() {
        let mut publisher = Publisher::default();
        let mut sink = Recorder::default();
        let no_image = |_: &Path| -> Result<Vec<u8>, String> { panic!("scenes publish no image") };
        publisher.sync(&scene_config(UiStyle::Soft), &mut sink, no_image).unwrap();
        publisher.sync(&scene_config(UiStyle::Soft), &mut sink, no_image).unwrap();
        assert_eq!(sink.events, ["profile"]);
        assert_eq!(sink.profiles[0].wallpaper, LoginWallpaper::Scene(SceneId::HarbourNeonSkyline));
        publisher.sync(&scene_config(UiStyle::Console), &mut sink, no_image).unwrap();
        assert_eq!(sink.events, ["profile", "profile"]);
        assert_eq!(sink.profiles[1].style, UiStyle::Console);
    }

    fn file_config(path: &Path) -> Config {
        let mut c = scene_config(UiStyle::Modern);
        c.wallpaper.source = WallpaperSource::File(path.to_owned());
        c
    }

    #[test]
    fn an_image_is_published_before_the_profile_that_refers_to_it_and_only_when_it_changed() {
        let dir = std::env::temp_dir().join(format!("mojave-publish-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("photo.png");
        std::fs::write(&file, b"v1").unwrap();
        let mut publisher = Publisher::default();
        let mut sink = Recorder::default();
        let load = |_: &Path| Ok(vec![0u8; 5]);
        publisher.sync(&file_config(&file), &mut sink, load).unwrap();
        publisher.sync(&file_config(&file), &mut sink, |_: &Path| panic!("unchanged source")).unwrap();
        assert_eq!(sink.events, ["wallpaper:5", "profile"]);
        assert_eq!(sink.profiles[0].wallpaper, LoginWallpaper::Image);

        std::fs::write(&file, b"version two").unwrap();
        publisher.sync(&file_config(&file), &mut sink, load).unwrap();
        assert_eq!(sink.events, ["wallpaper:5", "profile", "wallpaper:5"], "the profile itself did not change");

        let mut private = file_config(&file);
        private.wallpaper.login_screen = false;
        publisher.sync(&private, &mut sink, load).unwrap();
        assert_eq!(sink.profiles.last().unwrap().wallpaper, LoginWallpaper::Scene(SceneId::FujiDawnLake));
        publisher.sync(&file_config(&file), &mut sink, load).unwrap();
        assert_eq!(sink.events.last().map(String::as_str), Some("profile"));
        assert_eq!(
            sink.events.iter().filter(|e| e.starts_with("wallpaper")).count(),
            3,
            "re-sent after the scene profile removed it"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_real_png_goes_through_decode_downscale_and_encode() {
        let dir = std::env::temp_dir().join(format!("mojave-publish-png-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big = picture(3200, 1800, |x, y| [(x % 251) as u8, (y % 241) as u8, 90, 255]);
        let file = dir.join("big.png");
        std::fs::write(&file, library::encode_png(&big).unwrap()).unwrap();
        let png = prepare_png(&file).unwrap();
        let out = library::decode_bytes(&png).unwrap();
        assert_eq!((out.width, out.height), (2560, 1440));
        let small = picture(64, 48, |x, y| [x as u8, y as u8, 7, 255]);
        std::fs::write(&file, library::encode_png(&small).unwrap()).unwrap();
        let same = library::decode_bytes(&prepare_png(&file).unwrap()).unwrap();
        assert_eq!(same, small, "small pictures are re-encoded losslessly and untouched");
        std::fs::write(&file, b"not an image").unwrap();
        assert!(prepare_png(&file).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_image_falls_back_to_a_scene_profile_and_is_retried() {
        let mut publisher = Publisher::default();
        let mut sink = Recorder { fail_wallpaper: true, ..Default::default() };
        let config = file_config(Path::new("/nonexistent/photo.png"));
        let err = publisher.sync(&config, &mut sink, |_| Ok(vec![0u8; 3])).unwrap_err();
        assert_eq!(err, "refused");
        assert_eq!(sink.profiles[0].wallpaper, LoginWallpaper::Scene(SceneId::FujiDawnLake));
        sink.fail_wallpaper = false;
        publisher.sync(&config, &mut sink, |_| Ok(vec![0u8; 3])).unwrap();
        assert_eq!(sink.events, ["profile", "wallpaper:3", "profile"]);
        assert_eq!(sink.profiles[1].wallpaper, LoginWallpaper::Image);
    }
}
