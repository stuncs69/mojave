use std::cell::{Cell, Ref, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use gtk::{gio, glib};
use mojave_core::config::PowerProfile;
use mojave_core::system::{AudioState, BatteryInfo, NetworkState, SystemSample};
use mojave_platform::Platform;

use crate::ctx::Listeners;

pub const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);
pub const STATUS_INTERVAL: Duration = Duration::from_secs(5);

pub const HISTORY: usize = 60;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    pub battery: Option<BatteryInfo>,
    pub audio: AudioState,
    pub network: NetworkState,
    pub brightness: Option<f32>,
    pub profile: PowerProfile,
}

struct Inner {
    platform: Platform,
    history: RefCell<VecDeque<SystemSample>>,
    status: RefCell<Status>,
    sample_listeners: Listeners<SystemSample>,
    status_listeners: Listeners<Status>,
    started: Cell<bool>,
    status_inflight: Cell<bool>,
}

#[derive(Clone)]
pub struct Feed(Rc<Inner>);

impl Feed {
    pub fn new(platform: Platform) -> Self {
        Feed(Rc::new(Inner {
            platform,
            history: RefCell::new(VecDeque::with_capacity(HISTORY)),
            status: RefCell::default(),
            sample_listeners: RefCell::default(),
            status_listeners: RefCell::default(),
            started: Cell::new(false),
            status_inflight: Cell::new(false),
        }))
    }

    fn ensure_started(&self) {
        if self.0.started.replace(true) {
            return;
        }
        self.sample_now();
        self.refresh_status();
        let weak = Rc::downgrade(&self.0);
        glib::timeout_add_local(SAMPLE_INTERVAL, move || match weak.upgrade() {
            Some(inner) => {
                Feed(inner).sample_now();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        let weak = Rc::downgrade(&self.0);
        glib::timeout_add_local(STATUS_INTERVAL, move || match weak.upgrade() {
            Some(inner) => {
                Feed(inner).refresh_status();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }

    fn sample_now(&self) {
        let system = self.0.platform.system.clone();
        let weak = Rc::downgrade(&self.0);
        glib::spawn_future_local(async move {
            let Ok(sample) = gio::spawn_blocking(move || system.sample()).await else { return };
            let Some(inner) = weak.upgrade() else { return };
            {
                let mut h = inner.history.borrow_mut();
                if h.len() == HISTORY {
                    h.pop_front();
                }
                h.push_back(sample.clone());
            }
            let listeners: Vec<_> = inner.sample_listeners.borrow().clone();
            for l in listeners {
                l(&sample);
            }
        });
    }

    pub fn refresh_status(&self) {
        if self.0.status_inflight.replace(true) {
            return;
        }
        let p = self.0.platform.clone();
        let weak = Rc::downgrade(&self.0);
        glib::spawn_future_local(async move {
            let res = gio::spawn_blocking(move || Status {
                battery: p.power.battery(),
                audio: p.audio.state(),
                network: p.network.state(),
                brightness: p.display.brightness(),
                profile: p.power.profile(),
            })
            .await;
            let Some(inner) = weak.upgrade() else { return };
            inner.status_inflight.set(false);
            let Ok(status) = res else { return };
            if *inner.status.borrow() == status {
                return;
            }
            *inner.status.borrow_mut() = status.clone();
            let listeners: Vec<_> = inner.status_listeners.borrow().clone();
            for l in listeners {
                l(&status);
            }
        });
    }

    pub fn latest(&self) -> Option<SystemSample> {
        self.0.history.borrow().back().cloned()
    }

    pub fn history(&self) -> Ref<'_, VecDeque<SystemSample>> {
        self.ensure_started();
        self.0.history.borrow()
    }

    pub fn status(&self) -> Ref<'_, Status> {
        self.ensure_started();
        self.0.status.borrow()
    }

    pub fn connect_sample(&self, f: impl Fn(&SystemSample) + 'static) {
        self.0.sample_listeners.borrow_mut().push(Rc::new(f));
        self.ensure_started();
    }

    pub fn connect_status(&self, f: impl Fn(&Status) + 'static) {
        self.0.status_listeners.borrow_mut().push(Rc::new(f));
        self.ensure_started();
    }
}
