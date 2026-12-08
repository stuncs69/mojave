use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

impl std::str::FromStr for Urgency {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "low" => Ok(Urgency::Low),
            "normal" => Ok(Urgency::Normal),
            "critical" => Ok(Urgency::Critical),
            other => Err(format!("unknown urgency `{other}` (low, normal, critical)")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NewNotification {
    pub app: String,
    pub summary: String,
    pub body: String,
    pub urgency: Urgency,
    pub icon: Option<String>,
    pub replaces: Option<u32>,
    pub actions: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    pub urgency: Urgency,
    pub icon: Option<String>,
    pub actions: Vec<(String, String)>,
    pub timestamp: u64,
    pub read: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Added {
    pub notification: Notification,
    pub popup: bool,
}

#[derive(Debug, Clone)]
pub struct NotificationStore {
    next_id: u32,
    items: VecDeque<Notification>,
    limit: usize,
    pub do_not_disturb: bool,
}

impl NotificationStore {
    pub fn new(limit: usize) -> Self {
        Self { next_id: 1, items: VecDeque::new(), limit: limit.max(1), do_not_disturb: false }
    }

    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit.max(1);
        self.items.truncate(self.limit);
    }

    pub fn add(&mut self, n: NewNotification, now: u64) -> Added {
        let id = match n.replaces.filter(|id| self.items.iter().any(|i| i.id == *id)) {
            Some(id) => {
                self.items.retain(|i| i.id != id);
                id
            }
            None => {
                let id = self.next_id;
                self.next_id = self.next_id.wrapping_add(1).max(1);
                id
            }
        };
        let notification = Notification {
            id,
            app: n.app,
            summary: n.summary,
            body: n.body,
            urgency: n.urgency,
            icon: n.icon,
            actions: n.actions,
            timestamp: now,
            read: false,
        };
        self.items.push_front(notification.clone());
        self.items.truncate(self.limit);
        let popup = !self.do_not_disturb || notification.urgency == Urgency::Critical;
        Added { notification, popup }
    }

    pub fn dismiss(&mut self, id: u32) -> bool {
        let before = self.items.len();
        self.items.retain(|i| i.id != id);
        before != self.items.len()
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn mark_all_read(&mut self) {
        self.items.iter_mut().for_each(|i| i.read = true);
    }

    pub fn unread(&self) -> usize {
        self.items.iter().filter(|i| !i.read).count()
    }

    pub fn history(&self) -> impl ExactSizeIterator<Item = &Notification> {
        self.items.iter()
    }

    pub fn get(&self, id: u32) -> Option<&Notification> {
        self.items.iter().find(|i| i.id == id)
    }
}

pub fn relative_age(timestamp: u64, now: u64) -> String {
    let d = now.saturating_sub(timestamp);
    match d {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", d / 60),
        3600..=86_399 => format!("{}h", d / 3600),
        _ => format!("{}d", d / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(summary: &str) -> NewNotification {
        NewNotification { app: "test".into(), summary: summary.into(), ..Default::default() }
    }

    #[test]
    fn newest_first_and_capped() {
        let mut s = NotificationStore::new(2);
        s.add(n("a"), 1);
        s.add(n("b"), 2);
        s.add(n("c"), 3);
        let titles: Vec<_> = s.history().map(|i| i.summary.as_str()).collect();
        assert_eq!(titles, ["c", "b"]);
    }

    #[test]
    fn replaces_keeps_id() {
        let mut s = NotificationStore::new(10);
        let first = s.add(n("50%"), 1).notification.id;
        let again = s.add(NewNotification { replaces: Some(first), ..n("80%") }, 2).notification;
        assert_eq!(again.id, first);
        assert_eq!(s.history().len(), 1);

        let fresh = s.add(NewNotification { replaces: Some(999), ..n("x") }, 3).notification;
        assert_ne!(fresh.id, 999);
    }

    #[test]
    fn dnd_suppresses_all_but_critical() {
        let mut s = NotificationStore::new(10);
        s.do_not_disturb = true;
        assert!(!s.add(n("quiet"), 1).popup);
        assert!(s.add(NewNotification { urgency: Urgency::Critical, ..n("loud") }, 2).popup);
        assert_eq!(s.unread(), 2);
        s.mark_all_read();
        assert_eq!(s.unread(), 0);
    }

    #[test]
    fn ages() {
        assert_eq!(relative_age(100, 130), "now");
        assert_eq!(relative_age(0, 7300), "2h");
    }
}
