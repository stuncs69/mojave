use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use mojave_core::ipc::{Event, Request, Response};
use mojave_core::tray::{TrayItem, TrayPixmap, TrayStatus};
use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, Message, OwnedObjectPath, Variant, fdo, interface};

use super::bus::{self, Props, call, prop};
use super::menu::{self, Layout};
use crate::daemon::Daemon;

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
const DEFAULT_PATH: &str = "/StatusNotifierItem";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const MENU: &str = "com.canonical.dbusmenu";
const ICON_SIZE: i32 = 22;
const COALESCE: Duration = Duration::from_millis(50);

type RawPixmap = (i32, i32, Vec<u8>);

struct Entry {
    dest: String,
    path: String,
    owner: Option<String>,
    menu: Option<String>,
    item: TrayItem,
}

#[derive(Default)]
pub struct TrayState {
    entries: Mutex<Vec<Entry>>,
    conn: OnceLock<Connection>,
    pending: Mutex<HashMap<String, bool>>,
}

impl TrayState {
    fn lock(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn items(&self) -> Vec<TrayItem> {
        self.lock().iter().map(|e| e.item.clone()).collect()
    }

    fn pending(&self) -> MutexGuard<'_, HashMap<String, bool>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn mark_changed(&self, id: &str) -> bool {
        let mut pending = self.pending();
        match pending.get_mut(id) {
            Some(changed) => {
                *changed = true;
                false
            }
            None => {
                pending.insert(id.to_owned(), false);
                true
            }
        }
    }

    fn begin_fetch(&self, id: &str) {
        if let Some(changed) = self.pending().get_mut(id) {
            *changed = false;
        }
    }

    fn fetch_again(&self, id: &str) -> bool {
        let mut pending = self.pending();
        if pending.get(id) == Some(&true) {
            return true;
        }
        pending.remove(id);
        false
    }
}

fn publish(daemon: &Daemon, entries: &[Entry]) {
    daemon.hub.broadcast(Event::Tray(entries.iter().map(|e| e.item.clone()).collect()));
}

fn parse_service(service: &str, sender: Option<&str>) -> Option<(String, String)> {
    if service.starts_with('/') {
        Some((sender?.to_owned(), service.to_owned()))
    } else if service.is_empty() {
        None
    } else if let Some((bus, rest)) = service.split_once('/') {
        Some((bus.to_owned(), format!("/{rest}")))
    } else {
        Some((service.to_owned(), DEFAULT_PATH.to_owned()))
    }
}

fn pick_pixmap(pixmaps: Vec<RawPixmap>) -> Option<TrayPixmap> {
    pixmaps
        .into_iter()
        .filter(|(w, h, data)| *w > 0 && *h > 0 && data.len() as u64 == *w as u64 * *h as u64 * 4)
        .min_by_key(|(w, ..)| (*w < ICON_SIZE, w.abs_diff(ICON_SIZE)))
        .map(|(width, height, argb)| TrayPixmap { width, height, argb })
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.is_empty())
}

fn build(id: &str, props: &Props) -> (TrayItem, Option<String>) {
    let status = match prop::<String>(props, "Status").as_deref() {
        Some("Passive") => TrayStatus::Passive,
        Some("NeedsAttention") => TrayStatus::NeedsAttention,
        _ => TrayStatus::Active,
    };
    let mut icon_name = non_empty(prop(props, "IconName"));
    let mut icon_pixmap = prop(props, "IconPixmap").and_then(pick_pixmap);
    if status == TrayStatus::NeedsAttention {
        let name = non_empty(prop(props, "AttentionIconName"));
        let pixmap = prop(props, "AttentionIconPixmap").and_then(pick_pixmap);
        if name.is_some() || pixmap.is_some() {
            icon_name = name;
            icon_pixmap = pixmap;
        }
    }
    let tooltip = prop::<(String, Vec<RawPixmap>, String, String)>(props, "ToolTip")
        .and_then(|(_, _, title, description)| non_empty(Some(title)).or(non_empty(Some(description))));
    let menu = prop::<OwnedObjectPath>(props, "Menu").map(|p| p.to_string()).filter(|p| p != "/");
    let item = TrayItem {
        id: id.to_owned(),
        title: non_empty(prop(props, "Title"))
            .or_else(|| non_empty(prop(props, "Id")))
            .unwrap_or_else(|| id.to_owned()),
        status,
        icon_name,
        icon_theme_path: non_empty(prop(props, "IconThemePath")),
        icon_pixmap,
        tooltip,
        has_menu: menu.is_some(),
        item_is_menu: prop(props, "ItemIsMenu").unwrap_or(false),
    };
    (item, menu)
}

async fn fetch(conn: &Connection, dest: &str, path: &str) -> Props {
    let Ok(reply) = call(conn, dest, path, PROPERTIES, "GetAll", &(ITEM,)).await else {
        return Props::new();
    };
    reply.body().deserialize::<Props>().unwrap_or_default()
}

async fn owner_of(conn: &Connection, name: &str) -> Option<String> {
    let reply =
        call(conn, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "GetNameOwner", &(name,))
            .await
            .ok()?;
    reply.body().deserialize::<String>().ok()
}

fn stable_owner(before: Option<String>, after: Option<String>) -> Option<String> {
    before.filter(|b| after.as_ref() == Some(b))
}

async fn register(conn: &Connection, daemon: &Daemon, dest: String, path: String) -> Result<Option<String>, String> {
    let id = format!("{dest}{path}");
    if daemon.tray.lock().iter().any(|e| e.item.id == id) {
        return Ok(None);
    }
    let before = owner_of(conn, &dest).await;
    let props = fetch(conn, &dest, &path).await;
    if props.is_empty() {
        return Err(format!("{id} did not answer for its properties"));
    }
    let owner = stable_owner(before, owner_of(conn, &dest).await).ok_or_else(|| format!("{dest} is not on the bus"))?;
    let (item, menu) = build(&id, &props);
    let mut entries = daemon.tray.lock();
    if entries.iter().any(|e| e.item.id == id) {
        return Ok(None);
    }
    entries.push(Entry { dest, path, owner: Some(owner), menu, item });
    publish(daemon, &entries);
    Ok(Some(id))
}

async fn refresh(conn: Connection, daemon: Arc<Daemon>, id: String) {
    loop {
        tokio::time::sleep(COALESCE).await;
        daemon.tray.begin_fetch(&id);
        update(&conn, &daemon, &id).await;
        if !daemon.tray.fetch_again(&id) {
            return;
        }
    }
}

async fn update(conn: &Connection, daemon: &Daemon, id: &str) {
    let Some((dest, path)) =
        daemon.tray.lock().iter().find(|e| e.item.id == id).map(|e| (e.dest.clone(), e.path.clone()))
    else {
        return;
    };
    let props = fetch(conn, &dest, &path).await;
    if props.is_empty() {
        return;
    }
    let (item, menu) = build(id, &props);
    let mut entries = daemon.tray.lock();
    let Some(entry) = entries.iter_mut().find(|e| e.item.id == id) else { return };
    entry.menu = menu;
    if entry.item != item {
        entry.item = item;
        publish(daemon, &entries);
    }
}

struct Watcher {
    daemon: Arc<Daemon>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let sender = header.sender().map(|s| s.to_string());
        let (dest, path) = parse_service(service, sender.as_deref())
            .ok_or_else(|| fdo::Error::InvalidArgs(format!("invalid status notifier item {service:?}")))?;
        if owner_of(conn, &dest).await.is_none() {
            return Err(fdo::Error::InvalidArgs(format!("{dest} is not on the bus")));
        }
        let (conn, daemon, emitter) = (conn.clone(), self.daemon.clone(), emitter.into_owned());
        tokio::spawn(async move {
            match register(&conn, &daemon, dest, path).await {
                Ok(Some(id)) => {
                    let _ = Self::status_notifier_item_registered(&emitter, &id).await;
                }
                Ok(None) => {}
                Err(e) => eprintln!("mojaved: ignoring tray item: {e}"),
            }
        });
        Ok(())
    }

    async fn register_status_notifier_host(
        &self,
        _service: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        Ok(Self::status_notifier_host_registered(&emitter).await?)
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.daemon.tray.lock().iter().map(|e| e.item.id.clone()).collect()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(emitter: &SignalEmitter<'_>, service: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(emitter: &SignalEmitter<'_>, service: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

pub async fn serve(daemon: Arc<Daemon>) {
    if let Err(e) = run(daemon).await {
        eprintln!("mojaved: system tray unavailable: {e}");
    }
}

fn changed_item(daemon: &Daemon, msg: &Message) -> Option<String> {
    let header = msg.header();
    if !header.member()?.starts_with("New") {
        return None;
    }
    let (sender, path) = (header.sender()?.as_str(), header.path()?.as_str());
    daemon.tray.lock().iter().find(|e| e.owner.as_deref() == Some(sender) && e.path == path).map(|e| e.item.id.clone())
}

async fn drop_items(daemon: &Daemon, emitter: &SignalEmitter<'_>, name: &str) {
    let gone = {
        let mut entries = daemon.tray.lock();
        let mut gone = Vec::new();
        entries.retain(|e| {
            let dead = e.dest == name || e.owner.as_deref() == Some(name);
            if dead {
                gone.push(e.item.id.clone());
            }
            !dead
        });
        if !gone.is_empty() {
            publish(daemon, &entries);
        }
        gone
    };
    for id in gone {
        let _ = Watcher::status_notifier_item_unregistered(emitter, &id).await;
    }
}

async fn run(daemon: Arc<Daemon>) -> zbus::Result<()> {
    let conn = Connection::session().await?;
    let mut owners = bus::owner_changes(&conn).await?;
    let mut signals = bus::signals(&conn, ITEM, None).await?;
    let _ = daemon.tray.conn.set(conn.clone());
    conn.object_server().at(WATCHER_PATH, Watcher { daemon: daemon.clone() }).await?;
    conn.request_name(WATCHER).await?;
    conn.request_name(format!("org.kde.StatusNotifierHost-{}", std::process::id()).as_str()).await?;
    eprintln!("mojaved: serving {WATCHER} on the session bus");
    let emitter = SignalEmitter::new(&conn, WATCHER_PATH)?;
    Watcher::status_notifier_host_registered(&emitter).await?;
    loop {
        tokio::select! {
            msg = bus::next(&mut owners) => match msg {
                Some(Ok(msg)) => {
                    if let Some(name) = bus::vanished(&msg) {
                        drop_items(&daemon, &emitter, &name).await;
                    }
                }
                Some(Err(_)) => {}
                None => return Ok(()),
            },
            msg = bus::next(&mut signals) => match msg {
                Some(Ok(msg)) => {
                    if let Some(id) = changed_item(&daemon, &msg)
                        && daemon.tray.mark_changed(&id)
                    {
                        tokio::spawn(refresh(conn.clone(), daemon.clone(), id));
                    }
                }
                Some(Err(_)) => {}
                None => return Ok(()),
            },
        }
    }
}

struct Target {
    conn: Connection,
    dest: String,
    path: String,
    menu: Option<String>,
}

fn target(daemon: &Daemon, id: &str) -> Result<Target, String> {
    let conn = daemon.tray.conn.get().ok_or("the system tray is not running")?.clone();
    daemon
        .tray
        .lock()
        .iter()
        .find(|e| e.item.id == id)
        .map(|e| Target { conn, dest: e.dest.clone(), path: e.path.clone(), menu: e.menu.clone() })
        .ok_or_else(|| format!("unknown tray item {id}"))
}

async fn item_call<B>(daemon: &Daemon, id: &str, method: &str, body: &B) -> Result<(), String>
where
    B: zbus::export::serde::Serialize + zbus::DynamicType,
{
    let t = target(daemon, id)?;
    call(&t.conn, &t.dest, &t.path, ITEM, method, body).await.map(drop)
}

async fn menu_target(daemon: &Daemon, id: &str) -> Result<(Connection, String, String), String> {
    let t = target(daemon, id)?;
    let menu = t.menu.ok_or_else(|| format!("tray item {id} has no menu"))?;
    Ok((t.conn, t.dest, menu))
}

async fn menu_layout(daemon: &Daemon, id: &str) -> Result<Vec<mojave_core::tray::TrayMenuItem>, String> {
    let (conn, dest, path) = menu_target(daemon, id).await?;
    let _ = call(&conn, &dest, &path, MENU, "AboutToShow", &(0i32,)).await;
    let reply = call(&conn, &dest, &path, MENU, "GetLayout", &(0i32, -1i32, Vec::<String>::new())).await?;
    let (_, layout) = reply.body().deserialize::<(u32, Layout)>().map_err(|e| e.to_string())?;
    Ok(menu::root(layout))
}

async fn menu_click(daemon: &Daemon, id: &str, item: i32) -> Result<(), String> {
    let (conn, dest, path) = menu_target(daemon, id).await?;
    call(&conn, &dest, &path, MENU, "Event", &(item, "clicked", Variant::from(0i32), 0u32)).await.map(drop)
}

pub async fn handle(daemon: &Daemon, request: Request) -> Response {
    let result = match request {
        Request::Tray => return Response::Tray(daemon.tray.items()),
        Request::TrayActivate { id, x, y } => item_call(daemon, &id, "Activate", &(x, y)).await,
        Request::TraySecondaryActivate { id, x, y } => item_call(daemon, &id, "SecondaryActivate", &(x, y)).await,
        Request::TrayContextMenu { id, x, y } => item_call(daemon, &id, "ContextMenu", &(x, y)).await,
        Request::TrayScroll { id, delta, vertical } => {
            item_call(daemon, &id, "Scroll", &(delta, if vertical { "vertical" } else { "horizontal" })).await
        }
        Request::TrayMenu { id } => {
            return match menu_layout(daemon, &id).await {
                Ok(items) => Response::TrayMenu(items),
                Err(message) => Response::Error { message },
            };
        }
        Request::TrayMenuClick { id, item } => menu_click(daemon, &id, item).await,
        _ => Err("not a tray request".into()),
    };
    match result {
        Ok(()) => Response::Ok,
        Err(message) => Response::Error { message },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::OwnedVariant;

    fn pixmap(w: i32) -> RawPixmap {
        (w, w, vec![0; (w * w * 4) as usize])
    }

    fn widths(pixmaps: Vec<RawPixmap>) -> Option<i32> {
        pick_pixmap(pixmaps).map(|p| p.width)
    }

    #[test]
    fn pixmap_prefers_smallest_at_least_22() {
        assert_eq!(widths(vec![pixmap(16), pixmap(48), pixmap(24), pixmap(32)]), Some(24));
        assert_eq!(widths(vec![pixmap(22), pixmap(16)]), Some(22));
    }

    #[test]
    fn pixmap_falls_back_to_largest_below() {
        assert_eq!(widths(vec![pixmap(8), pixmap(16), pixmap(12)]), Some(16));
    }

    #[test]
    fn pixmap_skips_malformed() {
        assert_eq!(widths(vec![(24, 24, vec![0; 10]), (0, 0, vec![]), pixmap(16)]), Some(16));
        assert_eq!(widths(vec![]), None);
    }

    #[test]
    fn owner_must_be_stable() {
        let o = |s: &str| Some(s.to_owned());
        assert_eq!(stable_owner(o(":1.2"), o(":1.2")), o(":1.2"));
        assert_eq!(stable_owner(o(":1.2"), o(":1.3")), None);
        assert_eq!(stable_owner(o(":1.2"), None), None);
        assert_eq!(stable_owner(None, o(":1.2")), None);
    }

    #[test]
    fn service_parsing() {
        assert_eq!(parse_service("/Foo/Bar", Some(":1.7")), Some((":1.7".into(), "/Foo/Bar".into())));
        assert_eq!(parse_service("/Foo", None), None);
        assert_eq!(parse_service("org.app.Item", Some(":1.7")), Some(("org.app.Item".into(), DEFAULT_PATH.into())));
        assert_eq!(parse_service(":1.9/org/ayatana", None), Some((":1.9".into(), "/org/ayatana".into())));
        assert_eq!(parse_service("", Some(":1.7")), None);
    }

    #[test]
    fn attention_icon_replaces_normal() {
        let mut props = Props::new();
        let own = |v: &str| OwnedVariant::try_from(Variant::from(v)).unwrap();
        props.insert("Status".into(), own("NeedsAttention"));
        props.insert("IconName".into(), own("normal"));
        props.insert("AttentionIconName".into(), own("alert"));
        props.insert("Title".into(), own(""));
        let (item, menu) = build(":1.2/x", &props);
        assert_eq!(item.status, TrayStatus::NeedsAttention);
        assert_eq!(item.icon_name.as_deref(), Some("alert"));
        assert_eq!(item.title, ":1.2/x");
        assert!(menu.is_none() && !item.has_menu);
    }

    #[test]
    fn change_bursts_share_one_refresh() {
        let tray = TrayState::default();
        assert!(tray.mark_changed("a"), "the first change starts a refresh");
        assert!(!tray.mark_changed("a"), "changes before its fetch ride along");
        assert!(tray.mark_changed("b"), "items refresh independently");
        tray.begin_fetch("a");
        assert!(!tray.fetch_again("a"));
        assert!(tray.mark_changed("a"), "a change after the refresh ended starts another");
        tray.begin_fetch("a");
        assert!(!tray.mark_changed("a"));
        assert!(tray.fetch_again("a"), "a change during the fetch needs another fetch");
        tray.begin_fetch("a");
        assert!(!tray.fetch_again("a"));
    }
}
