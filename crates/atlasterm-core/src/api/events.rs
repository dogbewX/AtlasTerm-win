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
