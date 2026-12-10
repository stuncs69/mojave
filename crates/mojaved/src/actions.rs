use std::fs::OpenOptions;
use std::io;
use std::path::{Path, PathBuf};

use mojave_core::config::Action;
use mojave_core::ipc::{Osd, OsdKind, Response};
use mojave_core::notify::NewNotification;
use mojave_core::system::MIN_BRIGHTNESS;
use mojave_platform::{Platform, PlatformError, SessionAction};
use tokio::sync::Mutex;

use crate::daemon::{Daemon, err, offload};

const STEP: f32 = 0.05;

static LEVELS: Mutex<()> = Mutex::const_new(());

fn pictures_dir() -> PathBuf {
    std::env::var_os("XDG_PICTURES_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from).join("Pictures"))
}

fn screenshot_stem() -> String {
    let t = Platform::now();
    format!("Screenshot {:04}-{:02}-{:02} {:02}-{:02}-{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second)
}

fn reserve(dir: &Path, stem: &str) -> io::Result<PathBuf> {
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{stem}.png") } else { format!("{stem} ({n}).png") };
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

pub fn brightness_step(current: f32, up: bool) -> f32 {
    (current + if up { STEP } else { -STEP }).clamp(MIN_BRIGHTNESS, 1.0)
}

impl Daemon {
    pub async fn system_action(&self, action: Action) -> Response {
        let p = self.platform.clone();
        match action {
            Action::VolumeUp | Action::VolumeDown | Action::ToggleMute => {
                let _turn = LEVELS.lock().await;
                let osd = offload(move || {
                    let s = p.audio.state();
                    match action {
                        Action::ToggleMute => p.audio.set_muted(!s.muted)?,
                        Action::VolumeUp => {
                            if s.muted {
                                p.audio.set_muted(false)?;
                            }
                            p.audio.set_volume((s.volume + STEP).clamp(0.0, 1.0))?
                        }
                        _ => p.audio.set_volume((s.volume - STEP).clamp(0.0, 1.0))?,
                    }
                    let s = p.audio.state();
                    Ok(Osd { kind: OsdKind::Volume, level: s.volume, muted: s.muted })
                })
                .await;
                self.publish_osd(osd)
            }
            Action::BrightnessUp | Action::BrightnessDown => {
                let _turn = LEVELS.lock().await;
                let osd = offload(move || {
                    let current = p.display.brightness().ok_or(PlatformError::Unsupported("brightness control"))?;
                    let target = brightness_step(current, action == Action::BrightnessUp);
                    p.display.set_brightness(target)?;
                    Ok(Osd { kind: OsdKind::Brightness, level: p.display.brightness().unwrap_or(target), muted: false })
                })
                .await;
                self.publish_osd(osd)
            }
            Action::MediaPlayPause | Action::MediaNext | Action::MediaPrevious => {
                crate::mpris::control(&action).await.map_or_else(err, |()| Response::Ok)
            }
            Action::Lock => {
                offload(move || p.power.session(SessionAction::Lock)).await.map_or_else(err, |()| Response::Ok)
            }
            Action::Screenshot(mode) => {
                let stem = screenshot_stem();
                let saved = offload(move || {
                    let dir = pictures_dir().join("Screenshots");
                    std::fs::create_dir_all(&dir)?;
                    let path = reserve(&dir, &stem)?;
                    match p.display.screenshot(mode, &path) {
                        Ok(()) => Ok(Some(path)),
                        Err(e) => {
                            let _ = std::fs::remove_file(&path);
                            if matches!(e, PlatformError::Cancelled) { Ok(None) } else { Err(e) }
                        }
                    }
                })
                .await;
                match saved {
                    Ok(Some(path)) => {
                        self.notify_saved(path);
                        Response::Ok
                    }
                    Ok(None) => Response::Ok,
                    Err(e) => {
                        self.notify(NewNotification {
                            app: "Screenshot".into(),
                            summary: "Screenshot failed".into(),
                            body: e.clone(),
                            icon: Some("image".into()),
                            ..Default::default()
                        });
                        err(e)
                    }
                }
            }
            other => err(format!("{other:?} is not a daemon action")),
        }
    }

    fn publish_osd(&self, osd: Result<Osd, String>) -> Response {
        match osd {
            Ok(osd) => {
                self.hub.broadcast(mojave_core::ipc::Event::Osd(osd));
                Response::Ok
            }
            Err(e) => err(e),
        }
    }

    fn notify_saved(&self, file: PathBuf) {
        let dir = file.parent().map(PathBuf::from).unwrap_or_default();
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let n = NewNotification {
            app: "Screenshot".into(),
            summary: "Screenshot saved".into(),
            body: name,
            icon: Some("image".into()),
            actions: vec![("default".into(), "Open".into()), ("folder".into(), "Show in folder".into())],
            ..Default::default()
        };
        self.notify_with(n, move |d, key| {
            let target = if key == "folder" { dir.clone() } else { file.clone() };
            let p = d.platform.clone();
            tokio::task::spawn_blocking(move || {
                if let Err(e) = p.apps.open(&target) {
                    eprintln!("mojaved: opening {}: {e}", target.display());
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brightness_never_steps_below_the_minimum() {
        assert_eq!(brightness_step(0.08, false), MIN_BRIGHTNESS);
        assert_eq!(brightness_step(MIN_BRIGHTNESS, false), MIN_BRIGHTNESS);
        assert_eq!(brightness_step(0.0, false), MIN_BRIGHTNESS);
        assert_eq!(brightness_step(0.0, true), MIN_BRIGHTNESS);
        assert!((brightness_step(0.5, false) - 0.45).abs() < 1e-6);
        assert_eq!(brightness_step(0.98, true), 1.0);
    }

    #[test]
    fn screenshots_within_one_second_get_distinct_files() {
        let dir = std::env::temp_dir().join(format!("mojave-shots-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stem = "Screenshot 2026-12-10 09-41-07";
        let names: Vec<_> =
            (0..3).map(|_| reserve(&dir, stem).unwrap().file_name().unwrap().to_string_lossy().into_owned()).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(names, [format!("{stem}.png"), format!("{stem} (2).png"), format!("{stem} (3).png")]);
    }
}
