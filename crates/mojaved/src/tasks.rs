use std::sync::{Arc, Weak};
use std::time::Duration;

use mojave_core::ipc::{Event, Topic};
use mojave_platform::{PlatformError, WmEvent};
use tokio::time::{MissedTickBehavior, interval};

use crate::daemon::Daemon;

const SYSTEM_INTERVAL: Duration = Duration::from_secs(2);
const CONFIG_POLL: Duration = Duration::from_secs(5);
const WM_RETRY: Duration = Duration::from_secs(5);

pub async fn system(daemon: Arc<Daemon>) {
    loop {
        if !daemon.hub.wants(Topic::System) {
            daemon.hub.system_wake.notified().await;
            continue;
        }
        let platform = daemon.platform.clone();
        if let Ok(sample) = tokio::task::spawn_blocking(move || platform.system.sample()).await {
            daemon.hub.broadcast(Event::System(sample));
        }
        tokio::time::sleep(SYSTEM_INTERVAL).await;
    }
}

pub async fn config_poll(daemon: Arc<Daemon>) {
    let mut tick = interval(CONFIG_POLL);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    tick.tick().await;
    loop {
        tick.tick().await;
        daemon.reload_if_modified();
    }
}

pub fn watch_workspaces(daemon: &Arc<Daemon>) {
    let weak: Weak<Daemon> = Arc::downgrade(daemon);
    let platform = daemon.platform.clone();
    let spawned = std::thread::Builder::new().name("mojaved-wm".into()).spawn(move || {
        loop {
            let result = platform.wm.watch(&mut |event| {
                if let WmEvent::Workspaces(ws) = event
                    && let Some(d) = weak.upgrade()
                {
                    d.hub.broadcast(Event::Workspaces(ws));
                }
            });
            match result {
                Err(PlatformError::Unsupported(what)) => {
                    eprintln!("mojaved: no workspace events: {what} is not supported");
                    return;
                }
                Ok(()) => eprintln!("mojaved: window manager connection closed; retrying"),
                Err(e) => eprintln!("mojaved: workspace watch: {e}; retrying"),
            }
            std::thread::sleep(WM_RETRY);
            if weak.strong_count() == 0 {
                return;
            }
        }
    });
    if let Err(e) = spawned {
        eprintln!("mojaved: cannot start workspace watcher: {e}");
    }
}
