use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;

use mojave_platform::desktop_entry;

use crate::daemon::Daemon;

const MARKER: &str = "autostart.session";

fn session_key() -> Option<String> {
    ["MOJAVE_SESSION_ID", "DBUS_SESSION_BUS_ADDRESS"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
}

fn claim(marker: &Path, key: &str) -> io::Result<bool> {
    if fs::read_to_string(marker).is_ok_and(|k| k == key) {
        return Ok(false);
    }
    if let Some(dir) = marker.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(marker, key)?;
    Ok(true)
}

pub async fn run(daemon: Arc<Daemon>) {
    let Some(key) = session_key() else {
        eprintln!("mojaved: autostart skipped: neither MOJAVE_SESSION_ID nor DBUS_SESSION_BUS_ADDRESS is set");
        return;
    };
    #[cfg(feature = "dbus")]
    tray_ready().await;
    let platform = daemon.platform.clone();
    let _ = tokio::task::spawn_blocking(move || {
        match claim(&mojave_core::paths::runtime_dir().join(MARKER), &key) {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => eprintln!("mojaved: autostart: recording the session: {e}"),
        }
        let entries = desktop_entry::scan_autostart(
            desktop_entry::autostart_user_dir().as_deref(),
            &desktop_entry::autostart_system_dirs(),
            &desktop_entry::current_desktops(),
        );
        for entry in entries.iter().filter(|e| e.enabled) {
            if let Err(e) = platform.apps.launch(&entry.app) {
                eprintln!("mojaved: autostart {}: {e}", entry.app.id);
            }
        }
    })
    .await;
}

#[cfg(feature = "dbus")]
async fn tray_ready() {
    use std::time::Duration;

    use crate::tray::bus::call;

    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    const POLL: Duration = Duration::from_millis(100);
    const GIVE_UP: Duration = Duration::from_secs(10);

    let Ok(conn) = zbus::Connection::session().await else { return };
    let owned = async || {
        let reply = call(
            &conn,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            &(WATCHER,),
        )
        .await;
        reply.is_ok_and(|m| m.body().deserialize::<bool>().unwrap_or(false))
    };
    let ready = async {
        while !owned().await {
            tokio::time::sleep(POLL).await;
        }
    };
    if tokio::time::timeout(GIVE_UP, ready).await.is_err() {
        eprintln!("mojaved: autostart: no {WATCHER} after {GIVE_UP:?}; starting apps anyway");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_each_session_once() {
        let dir = std::env::temp_dir().join(format!("mojave-autostart-marker-{}", std::process::id()));
        let marker = dir.join("nested").join(MARKER);
        assert!(claim(&marker, "1765400000.4242").unwrap());
        assert!(!claim(&marker, "1765400000.4242").unwrap());
        assert!(claim(&marker, "1765486400.977").unwrap());
        assert!(!claim(&marker, "1765486400.977").unwrap());
        fs::remove_dir_all(&dir).unwrap();
    }
}
