use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use mojave_platform::{SessionAction, screenlock};
use zbus::message::Header;
use zbus::{Connection, interface};

use crate::daemon::{Daemon, offload};
use crate::tray::bus;

const NAME: &str = "org.freedesktop.ScreenSaver";
const PATHS: [&str; 2] = ["/org/freedesktop/ScreenSaver", "/ScreenSaver"];

#[derive(Default)]
struct Cookies {
    next: AtomicU32,
    senders: Mutex<HashMap<u32, String>>,
}

#[derive(Clone)]
struct ScreenSaver {
    daemon: Arc<Daemon>,
    cookies: Arc<Cookies>,
}

#[interface(name = "org.freedesktop.ScreenSaver")]
impl ScreenSaver {
    fn inhibit(&self, application_name: &str, _reason: &str, #[zbus(header)] header: Header<'_>) -> u32 {
        let cookie = self.cookies.next.fetch_add(1, Ordering::Relaxed) + 1;
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        self.cookies.senders.lock().unwrap_or_else(PoisonError::into_inner).insert(cookie, sender);
        self.daemon
            .inhibitors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(cookie, application_name.to_owned());
        cookie
    }

    fn un_inhibit(&self, cookie: u32) {
        self.cookies.senders.lock().unwrap_or_else(PoisonError::into_inner).remove(&cookie);
        self.daemon.inhibitors.lock().unwrap_or_else(PoisonError::into_inner).remove(&cookie);
    }

    async fn lock(&self) -> zbus::fdo::Result<()> {
        let p = self.daemon.platform.clone();
        offload(move || p.power.session(SessionAction::Lock)).await.map_err(zbus::fdo::Error::Failed)
    }

    fn get_active(&self) -> bool {
        screenlock::active()
    }

    fn simulate_user_activity(&self) {}
}

pub async fn serve(daemon: Arc<Daemon>) {
    if let Err(e) = run(daemon).await {
        eprintln!("mojaved: D-Bus screensaver inhibition unavailable: {e}");
    }
}

fn release(daemon: &Daemon, cookies: &Cookies, name: &str) {
    let mut senders = cookies.senders.lock().unwrap_or_else(PoisonError::into_inner);
    let mut inhibitors = daemon.inhibitors.lock().unwrap_or_else(PoisonError::into_inner);
    senders.retain(|cookie, sender| {
        let keep = sender != name;
        if !keep {
            inhibitors.remove(cookie);
        }
        keep
    });
}

async fn run(daemon: Arc<Daemon>) -> zbus::Result<()> {
    let conn = Connection::session().await?;
    let mut owners = bus::owner_changes(&conn).await?;
    let cookies = Arc::new(Cookies::default());
    let service = ScreenSaver { daemon: daemon.clone(), cookies: cookies.clone() };
    for path in PATHS {
        conn.object_server().at(path, service.clone()).await?;
    }
    conn.request_name(NAME).await?;
    eprintln!("mojaved: serving {NAME} on the session bus");
    while let Some(msg) = bus::next(&mut owners).await {
        if let Some(name) = msg.ok().and_then(|m| bus::vanished(&m)) {
            release(&daemon, &cookies, &name);
        }
    }
    Ok(())
}
