//! Subscriptions, the events sent to them, and `events.subscribe`.
//!
//! Each notification carries the subscription id and a strictly increasing `seq`. Every
//! connection has a bounded outbound queue: when a slow client lets it fill, events are dropped
//! (their `seq` is consumed, so the client sees a gap), and [`Hub::publish`] sends
//! `events.resync` before the next event, which tells the client to refetch everything.
//!
//! An event never waits for room in a queue, because the hub is locked while it is sent.

use std::collections::BTreeSet;
use std::sync::mpsc::{SyncSender, TrySendError};

use serde_json::{json, Value};

use super::call::{unknown_keys, Call, Reply};
use super::error::RpcError;
use super::{lock, Server};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Topic {
    Repos,
    Worktrees,
    Attention,
    Settings,
}

impl Topic {
    fn parse(s: &str) -> Option<Topic> {
        Some(match s {
            "repos" => Topic::Repos,
            "worktrees" => Topic::Worktrees,
            "attention" => Topic::Attention,
            "settings" => Topic::Settings,
            _ => return None,
        })
    }
}

pub(super) struct Subscription {
    id: String,
    pub(super) conn: u64,
    topics: BTreeSet<Topic>,
    tx: SyncSender<String>,
    /// Last `seq` used. Dropped events still consume one.
    seq: u64,
    /// Events fired before the subscribe response was queued, held back so the response
    /// always arrives first. `None` once active.
    held: Option<Vec<String>>,
    /// Events were dropped since the last resync.
    dropped: bool,
}

pub(super) struct Hub {
    pub(super) subs: Vec<Subscription>,
    next_sub: u64,
    queue: usize,
}

impl Hub {
    /// Whether an active subscription listens to `topic`.
    pub(super) fn listens(&self, topic: Topic) -> bool {
        self.subs
            .iter()
            .any(|s| s.held.is_none() && s.topics.contains(&topic))
    }

    pub(super) fn new(queue: usize) -> Self {
        Self {
            subs: Vec::new(),
            next_sub: 1,
            queue,
        }
    }

    fn notification(method: &str, sub: &str, seq: u64, fields: &Value) -> String {
        let mut params = json!({ "subscription_id": sub, "seq": seq });
        if let Some(extra) = fields.as_object() {
            for (k, v) in extra {
                params[k] = v.clone();
            }
        }
        json!({ "jsonrpc": "2.0", "method": method, "params": params }).to_string()
    }

    pub(super) fn publish(&mut self, topic: Topic, method: &str, fields: &Value) {
        let queue = self.queue;
        self.subs.retain_mut(|sub| {
            if !sub.topics.contains(&topic) {
                return true;
            }
            if let Some(held) = &mut sub.held {
                sub.seq += 1;
                if held.len() < queue {
                    held.push(Self::notification(method, &sub.id, sub.seq, fields));
                } else {
                    sub.dropped = true;
                }
                return true;
            }
            // When events were lost, a resync goes first, then the current event. A resync
            // that cannot be queued yet does not use up a seq.
            if sub.dropped {
                let seq = sub.seq + 1;
                let resync = json!({
                    "jsonrpc": "2.0",
                    "method": "events.resync",
                    "params": { "subscription_id": sub.id, "seq": seq,
                                "reason": "events_dropped" },
                });
                match sub.tx.try_send(resync.to_string()) {
                    Ok(()) => {
                        sub.seq = seq;
                        sub.dropped = false;
                    }
                    Err(TrySendError::Full(_)) => {
                        sub.seq += 1; // this event is lost; its seq leaves a gap
                        return true;
                    }
                    Err(TrySendError::Disconnected(_)) => return false,
                }
            }
            sub.seq += 1;
            let msg = Self::notification(method, &sub.id, sub.seq, fields);
            match sub.tx.try_send(msg) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => sub.dropped = true,
                Err(TrySendError::Disconnected(_)) => return false,
            }
            true
        });
    }

    /// Flush what was held while the subscribe response was being queued.
    pub(super) fn activate(&mut self, id: &str) {
        let Some(sub) = self.subs.iter_mut().find(|s| s.id == id) else {
            return;
        };
        for msg in sub.held.take().unwrap_or_default() {
            if let Err(TrySendError::Full(_)) = sub.tx.try_send(msg) {
                sub.dropped = true;
            }
        }
    }
}

impl Server {
    // ---- events.subscribe ---------------------------------------------------

    pub(super) fn events_subscribe(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["topics"], "")?;
        let list = call
            .params
            .get("topics")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty())
            .ok_or_else(|| RpcError::invalid_params("topics", "Give at least one topic."))?;
        let mut topics = BTreeSet::new();
        for t in list {
            let topic = t
                .as_str()
                .and_then(Topic::parse)
                .ok_or_else(|| RpcError::invalid_params("topics", "Unknown topic."))?;
            if !topics.insert(topic) {
                return Err(RpcError::invalid_params("topics", "Topics must be unique."));
            }
        }
        let mut hub = lock(&self.hub);
        let id = format!("sub_{:x}", hub.next_sub);
        hub.next_sub += 1;
        hub.subs.push(Subscription {
            id: id.clone(),
            conn: call.conn.id,
            topics,
            tx: call.conn.tx.clone(),
            seq: 0,
            held: Some(Vec::new()),
            dropped: false,
        });
        Ok(Reply {
            result: json!({ "subscription_id": id, "topics": list, "seq": 0 }),
            activate: Some(id),
        })
    }
}
