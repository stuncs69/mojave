use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use mojave_core::ipc::Event;
use mojave_core::notify::{NewNotification, Urgency};
use tokio::sync::broadcast::error::RecvError;
use zbus::OwnedVariant;
use zbus::object_server::SignalEmitter;
use zbus::{connection, interface};

use crate::daemon::Daemon;

const PATH: &str = "/org/freedesktop/Notifications";
const NAME: &str = "org.freedesktop.Notifications";

const REASON_DISMISSED: u32 = 2;
const REASON_CLOSED_BY_CALL: u32 = 3;

type Open = Arc<Mutex<HashSet<u32>>>;

struct Notifications {
    daemon: Arc<Daemon>,
    open: Open,
}

#[interface(name = "org.freedesktop.Notifications")]
impl Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedVariant>,
        _expire_timeout: i32,
    ) -> u32 {
        let urgency = match hints.get("urgency").and_then(|v| v.downcast_ref::<u8>().ok()) {
            Some(0) => Urgency::Low,
            Some(2) => Urgency::Critical,
            _ => Urgency::Normal,
        };
        let n = NewNotification {
            app: app_name,
            summary,
            body,
            urgency,
            icon: (!app_icon.is_empty()).then_some(app_icon),
            replaces: (replaces_id != 0).then_some(replaces_id),
            actions: actions.as_chunks::<2>().0.iter().map(|[k, v]| (k.clone(), v.clone())).collect(),
        };
        let id = self.daemon.notify(n).id;
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        open.insert(id);

        if open.len() > 512 {
            let st = self.daemon.lock();
            open.retain(|id| st.store.get(*id).is_some());
        }
        id
    }

    async fn close_notification(&self, id: u32, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        let ours = self.open.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
        if self.daemon.dismiss(id) || ours {
            let _ = Self::notification_closed(&emitter, id, REASON_CLOSED_BY_CALL).await;
        }
    }

    fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["actions", "body", "icon-static", "persistence"]
    }

    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("Mojave", "Mojave Adaptive", env!("CARGO_PKG_VERSION"), "1.2")
    }

    #[zbus(signal)]
    async fn notification_closed(emitter: &SignalEmitter<'_>, id: u32, reason: u32) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, action_key: &str) -> zbus::Result<()>;
}

pub async fn serve(daemon: Arc<Daemon>) {
    if let Err(e) = run(daemon).await {
        eprintln!("mojaved: D-Bus notifications unavailable: {e}");
    }
}

async fn run(daemon: Arc<Daemon>) -> zbus::Result<()> {
    let open = Open::default();
    let mut events = daemon.hub.dbus_events.subscribe();
    let conn = connection::Builder::session()
        .name(NAME)
        .serve_at(PATH, Notifications { daemon, open: open.clone() })
        .build()
        .await?;
    eprintln!("mojaved: serving {NAME} on the session bus");
    let emitter = SignalEmitter::new(&conn, PATH)?;
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return Ok(()),
        };
        let closed: Vec<u32> = match event {
            Event::ActionInvoked { id, action } => {
                if open.lock().unwrap_or_else(PoisonError::into_inner).contains(&id) {
                    Notifications::action_invoked(&emitter, id, &action).await?;
                }
                continue;
            }
            Event::NotificationClosed { id } => {
                open.lock().unwrap_or_else(PoisonError::into_inner).remove(&id).then_some(id).into_iter().collect()
            }
            Event::NotificationsCleared => open.lock().unwrap_or_else(PoisonError::into_inner).drain().collect(),
            _ => continue,
        };
        for id in closed {
            Notifications::notification_closed(&emitter, id, REASON_DISMISSED).await?;
        }
    }
}
