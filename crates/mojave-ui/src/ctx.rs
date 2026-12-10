use std::cell::{Cell, Ref, RefCell};
use std::ops::Deref;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use mojave_core::config::{Action, Config};
use mojave_core::ipc::Event;
use mojave_core::notify::{NewNotification, Notification, NotificationStore};
use mojave_core::time::LocalTime;
use mojave_platform::{Platform, clock};

use crate::feed::Feed;
use crate::theme::ThemeController;

pub(crate) type Listeners<T> = RefCell<Vec<Rc<dyn Fn(&T)>>>;

pub trait Host {
    fn perform(&self, action: &Action);

    fn dismiss_overlays(&self) {}
}

pub struct CtxInner {
    pub platform: Platform,
    pub theme: ThemeController,
    pub config: ConfigHandle,
    pub notifier: Notifier,
    pub clock: Clock,
    pub feed: Feed,
    pub preview: bool,
    host: RefCell<Option<Rc<dyn Host>>>,
}

#[derive(Clone)]
pub struct Ctx(Rc<CtxInner>);

impl Deref for Ctx {
    type Target = CtxInner;

    fn deref(&self) -> &CtxInner {
        &self.0
    }
}

impl Ctx {
    pub fn new(platform: Platform, theme: ThemeController, config: ConfigHandle, clock: Clock, preview: bool) -> Self {
        let limit = config.get().notifications.history_limit as usize;
        let notifier = Notifier::new(limit);
        notifier.0.store.borrow_mut().do_not_disturb = config.get().notifications.do_not_disturb;
        let feed = Feed::new(platform.clone());
        theme.set_animations(config.get().appearance.animations);
        let animated = theme.clone();
        config.connect_changed(move |c| animated.set_animations(c.appearance.animations));
        Ctx(Rc::new(CtxInner { platform, theme, config, notifier, clock, feed, preview, host: RefCell::new(None) }))
    }

    pub fn set_host(&self, host: Rc<dyn Host>) {
        *self.0.host.borrow_mut() = Some(host);
    }

    pub fn perform(&self, action: Action) {
        let host = self.0.host.borrow().clone();
        if let Some(h) = host {
            h.perform(&action);
        }
    }

    pub fn dismiss_overlays(&self) {
        let host = self.0.host.borrow().clone();
        if let Some(h) = host {
            h.dismiss_overlays();
        }
    }

    pub fn notify(&self, app: &str, summary: &str, body: &str, icon: Option<&str>) -> u32 {
        self.notifier.notify(NewNotification {
            app: app.into(),
            summary: summary.into(),
            body: body.into(),
            icon: icon.map(Into::into),
            ..Default::default()
        })
    }
}

#[derive(Clone)]
pub struct ConfigHandle(Rc<ConfigInner>);

struct ConfigInner {
    path: Option<PathBuf>,
    config: RefCell<Config>,
    listeners: Listeners<Config>,
}

impl ConfigHandle {
    pub fn load(path: PathBuf) -> Self {
        let config = Config::load(&path).unwrap_or_else(|e| {
            eprintln!("mojave: {}: {e}; using defaults", path.display());
            Config::default()
        });
        ConfigHandle(Rc::new(ConfigInner {
            path: Some(path),
            config: RefCell::new(config),
            listeners: RefCell::default(),
        }))
    }

    pub fn in_memory(config: Config) -> Self {
        ConfigHandle(Rc::new(ConfigInner { path: None, config: RefCell::new(config), listeners: RefCell::default() }))
    }

    pub fn get(&self) -> Ref<'_, Config> {
        self.0.config.borrow()
    }

    pub fn path(&self) -> Option<&PathBuf> {
        self.0.path.as_ref()
    }

    pub fn update(&self, f: impl FnOnce(&mut Config)) {
        let mut next = self.get().clone();
        f(&mut next);
        if next == *self.get() {
            return;
        }
        if let Some(path) = &self.0.path
            && let Err(e) = next.save(path)
        {
            eprintln!("mojave: saving {}: {e}", path.display());
        }
        self.replace(next);
    }

    pub fn reload(&self) {
        if let Some(path) = &self.0.path {
            match Config::load(path) {
                Ok(c) => self.replace(c),
                Err(e) => eprintln!("mojave: reloading {}: {e}", path.display()),
            }
        }
    }

    fn replace(&self, next: Config) {
        if next == *self.get() {
            return;
        }
        *self.0.config.borrow_mut() = next;
        let listeners: Vec<_> = self.0.listeners.borrow().clone();
        let snapshot = self.get().clone();
        for l in listeners {
            l(&snapshot);
        }
    }

    pub fn connect_changed(&self, f: impl Fn(&Config) + 'static) {
        self.0.listeners.borrow_mut().push(Rc::new(f));
    }
}

#[derive(Clone)]
pub struct Notifier(Rc<NotifierInner>);

struct NotifierInner {
    store: RefCell<NotificationStore>,
    listeners: Listeners<Event>,
}

impl Notifier {
    fn new(limit: usize) -> Self {
        Notifier(Rc::new(NotifierInner {
            store: RefCell::new(NotificationStore::new(limit)),
            listeners: RefCell::default(),
        }))
    }

    pub fn store(&self) -> Ref<'_, NotificationStore> {
        self.0.store.borrow()
    }

    pub fn notify(&self, n: NewNotification) -> u32 {
        let added = self.0.store.borrow_mut().add(n, clock::unix_now());
        let id = added.notification.id;
        self.emit(&Event::Notification { notification: added.notification, popup: added.popup });
        id
    }

    pub fn ingest(&self, n: &Notification, local: Option<u32>) -> u32 {
        self.notify(NewNotification {
            app: n.app.clone(),
            summary: n.summary.clone(),
            body: n.body.clone(),
            urgency: n.urgency,
            icon: n.icon.clone(),
            replaces: local,
            actions: n.actions.clone(),
        })
    }

    pub fn dismiss(&self, id: u32) {
        if self.0.store.borrow_mut().dismiss(id) {
            self.emit(&Event::NotificationClosed { id });
        }
    }

    pub fn invoke(&self, id: u32, action: &str) {
        self.emit(&Event::ActionInvoked { id, action: action.into() });
        self.dismiss(id);
    }

    pub fn clear(&self) {
        self.0.store.borrow_mut().clear();
        self.emit(&Event::NotificationsCleared);
    }

    pub fn mark_all_read(&self) {
        self.0.store.borrow_mut().mark_all_read();
    }

    pub fn set_dnd(&self, enabled: bool) {
        if self.store().do_not_disturb != enabled {
            self.0.store.borrow_mut().do_not_disturb = enabled;
            self.emit(&Event::DoNotDisturb { enabled });
        }
    }

    pub fn connect(&self, f: impl Fn(&Event) + 'static) {
        self.0.listeners.borrow_mut().push(Rc::new(f));
    }

    fn emit(&self, e: &Event) {
        let listeners: Vec<_> = self.0.listeners.borrow().clone();
        for l in listeners {
            l(e);
        }
    }
}

pub struct Clock {
    anchor: Cell<Instant>,
    anchor_minute: Cell<Option<f64>>,
    scale: Cell<f64>,
}

impl Default for Clock {
    fn default() -> Self {
        Self { anchor: Cell::new(Instant::now()), anchor_minute: Cell::new(None), scale: Cell::new(1.0) }
    }
}

impl Clock {
    pub fn now(&self) -> LocalTime {
        let real = clock::now();
        match self.anchor_minute.get() {
            None => real,
            Some(m) => real.with_minute_of_day(m + self.anchor.get().elapsed().as_secs_f64() * self.scale.get() / 60.0),
        }
    }

    pub fn minute(&self) -> f64 {
        self.now().minute_of_day()
    }

    pub fn scale(&self) -> f64 {
        self.scale.get()
    }

    pub fn is_real(&self) -> bool {
        self.anchor_minute.get().is_none()
    }

    pub fn set_scale(&self, scale: f64) {
        let m = self.minute();
        self.anchor.set(Instant::now());
        self.anchor_minute.set(Some(m));
        self.scale.set(scale.max(0.0));
    }

    pub fn set_minute(&self, minute: f64) {
        self.anchor.set(Instant::now());
        self.anchor_minute.set(Some(minute.rem_euclid(1440.0)));
    }

    pub fn reset(&self) {
        self.anchor_minute.set(None);
        self.scale.set(1.0);
    }
}
