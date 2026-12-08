use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Instant, SystemTime};

use mojave_core::Config;
use mojave_core::ipc::{AppearanceInfo, Event, PROTOCOL_VERSION, Request, Response, StatusInfo};
use mojave_core::notify::{NewNotification, Notification, NotificationStore};
use mojave_platform::{Platform, clock::unix_now};
use tokio::sync::Notify;

use crate::appearance;
use crate::clock::Clock;
use crate::hub::{Hub, Queue};

pub struct State {
    pub config: Config,
    config_mtime: Option<SystemTime>,
    config_writable: bool,
    pub store: NotificationStore,
    pub clock: Clock,
}

pub struct Daemon {
    pub platform: Platform,
    pub config_path: PathBuf,
    pub hub: Hub,
    pub appearance_wake: Notify,
    started: Instant,
    state: Mutex<State>,
}

pub struct Caller {
    pub id: u64,
    pub queue: Option<Queue>,
}

fn mtime(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn err(message: impl ToString) -> Response {
    Response::Error { message: message.to_string() }
}

impl Daemon {
    pub fn new(platform: Platform, config_path: PathBuf) -> Self {
        let (config, writable) = match Config::load(&config_path) {
            Ok(c) => (c, true),
            Err(e) => {
                eprintln!("mojaved: {}: {e}; using defaults until it is fixed", config_path.display());
                (Config::default(), false)
            }
        };
        let mut store = NotificationStore::new(config.notifications.history_limit as usize);
        store.do_not_disturb = config.notifications.do_not_disturb;
        let state = State {
            config_mtime: mtime(&config_path),
            config_writable: writable,
            config,
            store,
            clock: Clock::default(),
        };
        Self {
            platform,
            config_path,
            hub: Hub::new(),
            appearance_wake: Notify::new(),
            started: Instant::now(),
            state: Mutex::new(state),
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub async fn handle(&self, request: Request, caller: &mut Caller) -> Response {
        match request {
            Request::Ping => Response::Pong { version: PROTOCOL_VERSION },
            Request::Status => Response::Status(self.status()),
            Request::Appearance => Response::Appearance(self.appearance()),
            Request::SetMode { mode } => self.update_config(|c| {
                c.appearance.mode = mode;
                Ok(())
            }),
            Request::SetTimeScale { scale } => {
                if !(scale.is_finite() && scale > 0.0 && scale <= 1e6) {
                    return err(format!("time scale must be in (0, 1000000], got {scale}"));
                }
                self.lock().clock.set_scale(scale);
                self.appearance_wake.notify_one();
                Response::Ok
            }
            Request::Notify(n) => Response::Notified { id: self.notify(n).id },
            Request::Notifications => Response::Notifications(self.lock().store.history().cloned().collect()),
            Request::Dismiss { id } => {
                if self.dismiss(id) {
                    Response::Ok
                } else {
                    err(format!("no notification {id}"))
                }
            }
            Request::ClearNotifications => {
                let mut st = self.lock();
                st.store.clear();
                self.hub.broadcast(Event::NotificationsCleared);
                Response::Ok
            }
            Request::SetDoNotDisturb { enabled } => self.update_config(|c| {
                c.notifications.do_not_disturb = enabled;
                Ok(())
            }),
            Request::GetConfig { key } => {
                let st = self.lock();
                match key {
                    None => Response::Config { value: st.config.to_toml() },
                    Some(key) => st.config.get_key(&key).map_or_else(err, |value| Response::Config { value }),
                }
            }
            Request::SetConfig { key, value } => {
                self.update_config(|c| c.set_key(&key, &value).map_err(|e| e.to_string()))
            }
            Request::ReloadConfig => self.reload().map_or_else(err, |_| Response::Ok),
            Request::System => {
                let p = self.platform.clone();
                blocking(move || Ok(Response::System(p.system.sample()))).await
            }
            Request::Workspaces => {
                let p = self.platform.clone();
                blocking(move || p.wm.workspaces().map(Response::Workspaces)).await
            }
            Request::FocusWorkspace { index } => {
                let p = self.platform.clone();
                blocking(move || p.wm.focus_workspace(index).map(|()| Response::Ok)).await
            }
            Request::Action(action) => {
                self.hub.broadcast(Event::Action(action));
                Response::Ok
            }
            Request::Subscribe { topics } => {
                self.hub.subscribe(caller.id, &topics, &mut caller.queue);
                Response::Ok
            }
        }
    }

    fn status(&self) -> StatusInfo {
        let st = self.lock();
        StatusInfo {
            version: env!("CARGO_PKG_VERSION").into(),
            pid: std::process::id(),
            uptime_secs: self.started.elapsed().as_secs(),
            platform: self.platform.name.into(),
            config_path: self.config_path.display().to_string(),
            subscribers: self.hub.count() as u32,
            notifications: st.store.history().len() as u32,
            do_not_disturb: st.store.do_not_disturb,
        }
    }

    pub fn appearance(&self) -> AppearanceInfo {
        let st = self.lock();
        appearance::compute(&st.config, &st.clock)
    }

    pub fn notify(&self, n: NewNotification) -> Notification {
        let mut st = self.lock();
        let added = st.store.add(n, unix_now());
        self.hub.broadcast(Event::Notification { notification: added.notification.clone(), popup: added.popup });
        added.notification
    }

    pub fn dismiss(&self, id: u32) -> bool {
        let mut st = self.lock();
        let found = st.store.dismiss(id);
        if found {
            self.hub.broadcast(Event::NotificationClosed { id });
        }
        found
    }

    fn update_config(&self, edit: impl FnOnce(&mut Config) -> Result<(), String>) -> Response {
        let mut st = self.lock();
        let mut config = st.config.clone();
        if let Err(e) = edit(&mut config) {
            return err(e);
        }
        if config == st.config {
            return Response::Ok;
        }
        if !st.config_writable {
            return err(format!(
                "{} has errors; fix it and run `mojavectl config reload` before changing settings",
                self.config_path.display()
            ));
        }
        if let Err(e) = config.save(&self.config_path) {
            return err(format!("saving {}: {e}", self.config_path.display()));
        }
        st.config_mtime = mtime(&self.config_path);
        self.install(&mut st, config);
        Response::Ok
    }

    pub fn reload(&self) -> Result<bool, String> {
        let config = Config::load(&self.config_path).map_err(|e| {
            let msg = format!("{}: {e}", self.config_path.display());
            eprintln!("mojaved: reload failed: {msg}");
            msg
        })?;
        let mut st = self.lock();
        st.config_mtime = mtime(&self.config_path);
        st.config_writable = true;
        if config == st.config {
            return Ok(false);
        }
        eprintln!("mojaved: config reloaded");
        self.install(&mut st, config);
        Ok(true)
    }

    pub fn reload_if_modified(&self) {
        let current = mtime(&self.config_path);
        if current != self.lock().config_mtime {
            let _ = self.reload();
        }
    }

    fn install(&self, st: &mut State, config: Config) {
        let n = &config.notifications;
        st.store.set_limit(n.history_limit as usize);
        let dnd_changed = st.store.do_not_disturb != n.do_not_disturb;
        st.store.do_not_disturb = n.do_not_disturb;
        let appearance_changed = st.config.appearance != config.appearance;
        st.config = config;
        if dnd_changed {
            self.hub.broadcast(Event::DoNotDisturb { enabled: st.store.do_not_disturb });
        }
        self.hub.broadcast(Event::ConfigChanged);
        if appearance_changed {
            self.appearance_wake.notify_one();
        }
    }
}

async fn blocking<F>(f: F) -> Response
where
    F: FnOnce() -> mojave_platform::Result<Response> + Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => err(e),
        Err(e) => err(format!("internal error: {e}")),
    }
}
