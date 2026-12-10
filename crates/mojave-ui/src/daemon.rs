use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io;
use std::rc::Rc;
use std::thread;
use std::time::Duration;

use gtk::glib;
use mojave_core::ipc::{Client, Event, Request, Response, Topic};

use crate::Ctx;

const RETRY: Duration = Duration::from_secs(5);

pub fn subscribe(topics: Vec<Topic>) -> async_channel::Receiver<Event> {
    subscribe_then(topics, || None)
}

pub fn subscribe_then(
    topics: Vec<Topic>,
    snapshot: impl Fn() -> Option<Event> + Send + 'static,
) -> async_channel::Receiver<Event> {
    let (tx, rx) = async_channel::bounded(64);
    thread::Builder::new()
        .name("mojaved-events".into())
        .spawn(move || {
            loop {
                if let Ok(mut client) = Client::connect()
                    && matches!(client.call(Request::Subscribe { topics: topics.clone() }), Ok(Response::Ok))
                {
                    if let Some(event) = snapshot()
                        && tx.send_blocking(event).is_err()
                    {
                        return;
                    }
                    while let Ok(event) = client.next_event() {
                        if tx.send_blocking(event).is_err() {
                            return;
                        }
                    }
                }
                if tx.is_closed() {
                    return;
                }
                thread::sleep(RETRY);
            }
        })
        .expect("spawn mojaved event thread");
    rx
}

pub async fn request(req: Request) -> io::Result<Response> {
    gtk::gio::spawn_blocking(move || Client::connect()?.call(req))
        .await
        .unwrap_or_else(|_| Err(io::Error::other("mojaved request thread panicked")))
}

pub fn bridge(ctx: &Ctx, run_actions: bool) {
    let ids: Rc<RefCell<HashMap<u32, u32>>> = Rc::default();

    let applying = Rc::new(Cell::new(false));

    {
        let (ids, applying) = (ids.clone(), applying.clone());
        ctx.notifier.connect(move |e| {
            if applying.get() {
                return;
            }
            let req = match e {
                Event::NotificationClosed { id } => {
                    ids.borrow_mut().remove(id).map(|remote| Request::Dismiss { id: remote })
                }
                Event::ActionInvoked { id, action } => ids
                    .borrow_mut()
                    .remove(id)
                    .map(|remote| Request::InvokeAction { id: remote, action: action.clone() }),
                Event::NotificationsCleared if !ids.borrow().is_empty() => {
                    ids.borrow_mut().clear();
                    Some(Request::ClearNotifications)
                }
                _ => None,
            };
            if let Some(req) = req {
                glib::spawn_future_local(async move {
                    let _ = request(req).await;
                });
            }
        });
    }

    let mut topics = vec![Topic::Notifications, Topic::Config];
    if run_actions {
        topics.push(Topic::Actions);
    }
    let rx = subscribe(topics);
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        while let Ok(event) = rx.recv().await {
            applying.set(true);
            match event {
                Event::Notification { notification, .. } => {
                    let local = ids.borrow().iter().find(|(_, r)| **r == notification.id).map(|(l, _)| *l);
                    let id = ctx.notifier.ingest(&notification, local);
                    ids.borrow_mut().insert(id, notification.id);
                }
                Event::NotificationClosed { id } => {
                    let local = ids.borrow().iter().find(|(_, r)| **r == id).map(|(l, _)| *l);
                    if let Some(local) = local {
                        ids.borrow_mut().remove(&local);
                        ctx.notifier.dismiss(local);
                    }
                }
                Event::NotificationsCleared => {
                    let mirrored: Vec<u32> = ids.borrow_mut().drain().map(|(l, _)| l).collect();
                    for local in mirrored {
                        ctx.notifier.dismiss(local);
                    }
                }
                Event::DoNotDisturb { enabled } => ctx.notifier.set_dnd(enabled),
                Event::ConfigChanged => ctx.config.reload(),
                Event::Action(action) => ctx.perform(action),
                _ => {}
            }
            applying.set(false);
        }
    });
}
