//! Event hub with bounded per-subscriber queues.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use super::wire::{ApiEvent, ConnId};

/// Maximum undelivered events per subscriber before `events_lost`.
pub const MAX_QUEUE_CAPACITY: usize = 1000;

struct Subscription {
    filters: Vec<String>,
    queue: VecDeque<ApiEvent>,
    closed: bool,
}

impl Subscription {
    fn matches(&self, name: &str) -> bool {
        self.filters.is_empty()
            || self.filters.iter().any(|f| match f.strip_suffix(".*") {
                Some(prefix) => name
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('.')),
                None => f == name,
            })
    }
}

#[derive(Default)]
pub struct ApiEventHub {
    subs: Mutex<HashMap<ConnId, Subscription>>,
}

impl ApiEventHub {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<ConnId, Subscription>> {
        self.subs.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn subscribe(&self, conn_id: ConnId, filters: Vec<String>) {
        self.lock().insert(
            conn_id,
            Subscription {
                filters,
                queue: VecDeque::new(),
                closed: false,
            },
        );
    }

    pub fn unsubscribe(&self, conn_id: ConnId) {
        self.lock().remove(&conn_id);
    }

    pub fn publish(&self, event: ApiEvent) {
        for sub in self.lock().values_mut() {
            if sub.closed || !sub.matches(&event.event) {
                continue;
            }
            if sub.queue.len() >= MAX_QUEUE_CAPACITY {
                sub.queue
                    .push_back(ApiEvent::new("events_lost", serde_json::json!({})));
                sub.closed = true;
            } else {
                sub.queue.push_back(event.clone());
            }
        }
    }

    /// Removes and returns the oldest queued event for a subscriber.
    pub fn dequeue(&self, conn_id: ConnId) -> Option<ApiEvent> {
        self.lock().get_mut(&conn_id)?.queue.pop_front()
    }

    /// Removes and returns every queued event for a subscriber.
    pub fn drain(&self, conn_id: ConnId) -> Vec<ApiEvent> {
        self.lock()
            .get_mut(&conn_id)
            .map(|s| s.queue.drain(..).collect())
            .unwrap_or_default()
    }

    /// True when the subscription overflowed (or does not exist).
    pub fn is_closed(&self, conn_id: ConnId) -> bool {
        self.lock().get(&conn_id).is_none_or(|s| s.closed)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn ev(name: &str) -> ApiEvent {
        ApiEvent::new(name, json!({}))
    }

    #[test]
    fn events_lost_after_1000_undrained() {
        let hub = ApiEventHub::new();
        hub.subscribe(1, vec![]);
        for i in 0..=MAX_QUEUE_CAPACITY {
            hub.publish(ApiEvent::new("tab.created", json!({"i": i})));
        }
        assert!(hub.is_closed(1));
        // Later publishes are dropped.
        hub.publish(ev("tab.created"));
        let drained = hub.drain(1);
        assert_eq!(drained.len(), MAX_QUEUE_CAPACITY + 1);
        assert!(drained[..MAX_QUEUE_CAPACITY]
            .iter()
            .all(|e| e.event == "tab.created"));
        assert_eq!(drained[MAX_QUEUE_CAPACITY].event, "events_lost");
    }

    #[test]
    fn events_lost_filters_exact_prefix_and_all() {
        let hub = ApiEventHub::new();
        hub.subscribe(1, vec!["tab.*".into()]);
        hub.subscribe(2, vec!["pane.focused".into()]);
        hub.subscribe(3, vec![]);
        for n in ["tab.created", "tab.moved", "pane.focused", "pane.created", "tabs.x"] {
            hub.publish(ev(n));
        }
        let names = |id| hub.drain(id).into_iter().map(|e| e.event).collect::<Vec<_>>();
        assert_eq!(names(1), vec!["tab.created", "tab.moved"]);
        assert_eq!(names(2), vec!["pane.focused"]);
        assert_eq!(names(3).len(), 5);
        assert!(!hub.is_closed(1));
        hub.unsubscribe(1);
        assert!(hub.is_closed(1));
    }
}
