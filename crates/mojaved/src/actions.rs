use std::path::PathBuf;

use mojave_core::config::Action;
use mojave_core::ipc::{Osd, OsdKind, Response};
use mojave_core::notify::NewNotification;
use mojave_platform::{Platform, PlatformError, SessionAction};

use crate::daemon::{Daemon, err, offload};

const STEP: f32 = 0.05;

fn pictures_dir() -> PathBuf {
    std::env::var_os("XDG_PICTURES_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from).join("Pictures"))
}

fn screenshot_path() -> PathBuf {
    let t = Platform::now();
    pictures_dir().join("Screenshots").join(format!(
        "Screenshot {:04}-{:02}-{:02} {:02}-{:02}-{:02}.png",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    ))
}

impl Daemon {
    pub async fn system_action(&self, action: Action) -> Response {
        let p = self.platform.clone();
        match action {
            Action::VolumeUp | Action::VolumeDown | Action::ToggleMute => {
                let osd = offload(move || {
                    let s = p.audio.state();
                    match action {
                        Action::ToggleMute => p.audio.set_muted(!s.muted)?,
                        Action::VolumeUp => p.audio.set_volume((s.volume + STEP).clamp(0.0, 1.0))?,
                        _ => p.audio.set_volume((s.volume - STEP).clamp(0.0, 1.0))?,
                    }
                    let s = p.audio.state();
                    Ok(Osd { kind: OsdKind::Volume, level: s.volume, muted: s.muted })
                })
                .await;
                self.publish_osd(osd)
            }
            Action::BrightnessUp | Action::BrightnessDown => {
                let osd = offload(move || {
                    let current = p.display.brightness().ok_or(PlatformError::Unsupported("brightness control"))?;
                    let delta = if action == Action::BrightnessUp { STEP } else { -STEP };
                    let target = (current + delta).clamp(0.0, 1.0);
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
                let path = screenshot_path();
                let target = path.clone();
                let saved = offload(move || {
                    if let Some(dir) = target.parent() {
                        std::fs::create_dir_all(dir)?;
                    }
                    match p.display.screenshot(mode, &target) {
                        Ok(()) => Ok(true),
                        Err(PlatformError::Cancelled) => Ok(false),
                        Err(e) => Err(e),
                    }
                })
                .await;
                match saved {
                    Ok(true) => {
                        self.notify_saved(path);
                        Response::Ok
                    }
                    Ok(false) => Response::Ok,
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
