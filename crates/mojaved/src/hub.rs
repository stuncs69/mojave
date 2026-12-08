use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mojave_core::ipc::{Event, ServerMessage, Topic, encode};
use tokio::sync::{Notify, mpsc};

pub type Queue = mpsc::Sender<Arc<str>>;

pub const QUEUE_LEN: usize = 128;

struct Subscriber {
    id: u64,
    topics: u8,
    queue: Queue,
}

fn bit(topic: Topic) -> u8 {
    1 << topic as u8
}

pub struct Hub {
    subs: Mutex<Vec<Subscriber>>,
    pub system_wake: Notify,
    #[cfg(feature = "dbus")]
    pub dbus_events: tokio::sync::broadcast::Sender<Event>,
}

impl Hub {
    pub fn new() -> Self {
        Self {
            subs: Mutex::default(),
            system_wake: Notify::new(),
            #[cfg(feature = "dbus")]
            dbus_events: tokio::sync::broadcast::channel(64).0,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Subscriber>> {
        self.subs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn subscribe(&self, id: u64, topics: &[Topic], queue: &mut Option<Queue>) {
        let mask = topics.iter().fold(0, |m, &t| m | bit(t));
        let mut subs = self.lock();
        if let Some(sub) = subs.iter_mut().find(|s| s.id == id) {
            sub.topics = mask;
        } else if let Some(queue) = queue.take() {
            subs.push(Subscriber { id, topics: mask, queue });
        }
        drop(subs);
        if mask & bit(Topic::System) != 0 {
            self.system_wake.notify_one();
        }
    }

    pub fn unsubscribe(&self, id: u64) {
        self.lock().retain(|s| s.id != id);
    }

    pub fn wants(&self, topic: Topic) -> bool {
        self.lock().iter().any(|s| s.topics & bit(topic) != 0)
    }

    pub fn count(&self) -> usize {
        self.lock().len()
    }

    pub fn broadcast(&self, event: Event) {
        let mask = bit(event.topic());
        let mut subs = self.lock();
        if subs.iter().any(|s| s.topics & mask != 0) {
            let line: Arc<str> = encode(&ServerMessage::Event { event: event.clone() }).into();
            subs.retain(|s| {
                if s.topics & mask == 0 {
                    return true;
                }
                match s.queue.try_send(line.clone()) {
                    Ok(()) => true,
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        eprintln!("mojaved: dropping client {} (not reading events)", s.id);
                        false
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => false,
                }
            });
        }
        drop(subs);
        #[cfg(feature = "dbus")]
        if mask == bit(Topic::Notifications) {
            let _ = self.dbus_events.send(event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivers_by_topic_and_drops_full_queues() {
        let hub = Hub::new();
        let (tx, mut rx) = mpsc::channel(2);
        let mut q = Some(tx);
        hub.subscribe(1, &[Topic::Config], &mut q);
        assert!(q.is_none());
        assert!(hub.wants(Topic::Config) && !hub.wants(Topic::System));

        hub.broadcast(Event::NotificationsCleared);
        hub.broadcast(Event::ConfigChanged);
        assert!(rx.try_recv().unwrap().contains("config_changed"));
        assert!(rx.try_recv().is_err());

        hub.subscribe(1, &[Topic::Notifications], &mut None);
        assert!(!hub.wants(Topic::Config));

        for _ in 0..3 {
            hub.broadcast(Event::NotificationsCleared);
        }
        assert_eq!(hub.count(), 0, "slow client is dropped");
        assert_eq!(rx.try_recv().unwrap().as_ref(), "{\"event\":{\"event\":\"notifications_cleared\"}}\n");
    }
}
