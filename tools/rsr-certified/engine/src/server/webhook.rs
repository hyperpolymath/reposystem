// SPDX-License-Identifier: MPL-2.0
// Copyright (c) Jonathan D.A. Jewell <j.d.a.jewell@open.ac.uk>
//! State shared by webhook requests

use crate::adapters::AdapterConfig;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, PoisonError};

/// How many recent deliveries are remembered.
const REMEMBERED: usize = 10_000;

type Delivery = [u8; 32];

/// Enabled platforms and the deliveries already processed.
pub struct WebhookState {
    configs: HashMap<String, AdapterConfig>,
    seen: Mutex<Seen>,
}

impl WebhookState {
    /// Accept webhooks for exactly the platforms in `configs`.
    pub fn new(configs: HashMap<String, AdapterConfig>) -> Self {
        Self {
            configs,
            seen: Mutex::new(Seen::new(REMEMBERED)),
        }
    }

    /// Settings of an enabled platform.
    pub fn config(&self, platform: &str) -> Option<&AdapterConfig> {
        self.configs.get(platform)
    }

    /// Record a verified delivery; false if it was already processed.
    ///
    /// The key is the platform and body. Delivery ID headers are not signed,
    /// so a replay could change them. The record is in memory only: it is
    /// bounded, and a restart clears it.
    pub fn first_time(&self, platform: &str, body: &[u8]) -> bool {
        let mut hasher = Sha256::new();
        hasher.update(platform);
        hasher.update([0]);
        hasher.update(body);
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(hasher.finalize().into())
    }
}

/// A set that forgets its oldest entry once full.
struct Seen {
    capacity: usize,
    order: VecDeque<Delivery>,
    set: HashSet<Delivery>,
}

impl Seen {
    fn new(capacity: usize) -> Self {
        Self {
            capacity,
            order: VecDeque::new(),
            set: HashSet::new(),
        }
    }

    fn insert(&mut self, delivery: Delivery) -> bool {
        if !self.set.insert(delivery) {
            return false;
        }
        self.order.push_back(delivery);
        if self.order.len() > self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.set.remove(&oldest);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seen_is_bounded_and_forgets_the_oldest() {
        let mut seen = Seen::new(2);
        assert!(seen.insert([1; 32]));
        assert!(!seen.insert([1; 32]));
        assert!(seen.insert([2; 32]));
        assert!(seen.insert([3; 32]));
        assert_eq!((seen.order.len(), seen.set.len()), (2, 2));
        assert!(!seen.insert([3; 32]));
        assert!(seen.insert([1; 32]));
    }
}
