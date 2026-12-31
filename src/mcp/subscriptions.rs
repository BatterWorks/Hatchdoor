//! Modern-surface tool-list change subscriptions (#170).
//!
//! `subscriptions/listen` is served by rmcp's `ServerHandler::listen` seam;
//! this module owns the cap on live subscriptions, enforced when a listen
//! request is established. Each agent key has its own.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The number of concurrent `subscriptions/listen` streams one agent key may
/// hold; surfaced in the rejection message.
pub(crate) const MAX_SUBSCRIPTIONS_PER_KEY: usize = 4;

/// Shared registry of live subscriptions per agent key, by its ID.
#[derive(Default)]
pub struct SubscriptionRegistry {
    counts: Mutex<HashMap<Arc<str>, usize>>,
}

impl SubscriptionRegistry {
    pub fn new() -> Self {
        Self::default()
    }
}

/// One acquired slot in [`SubscriptionRegistry`]; releasing on drop so every
/// exit path of `listen` (graceful end, cancellation, error) frees its place.
pub struct SubscriptionSlot {
    registry: Arc<SubscriptionRegistry>,
    key_id: Arc<str>,
}

impl SubscriptionRegistry {
    /// Acquire one live-subscription slot for this key, or fail when it
    /// already holds the maximum.
    pub fn try_acquire(self: &Arc<Self>, key_id: &Arc<str>) -> Option<SubscriptionSlot> {
        let mut counts = self.counts.lock().expect("subscription counts");
        let count = counts.entry(key_id.clone()).or_insert(0);
        if *count >= MAX_SUBSCRIPTIONS_PER_KEY {
            return None;
        }
        *count += 1;
        drop(counts);
        Some(SubscriptionSlot {
            registry: self.clone(),
            key_id: key_id.clone(),
        })
    }

    fn release(&self, key_id: &Arc<str>) {
        let mut counts = self.counts.lock().expect("subscription counts");
        if let Some(count) = counts.get_mut(key_id) {
            *count -= 1;
            if *count == 0 {
                counts.remove(key_id);
            }
        }
    }
}

impl Drop for SubscriptionSlot {
    fn drop(&mut self) {
        self.registry.release(&self.key_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(value: &str) -> Arc<str> {
        Arc::from(value)
    }

    #[test]
    fn four_subscriptions_are_admitted_and_the_fifth_is_rejected() {
        let registry = Arc::new(SubscriptionRegistry::new());
        let t = key("one");
        let mut slots = Vec::new();
        for _ in 0..MAX_SUBSCRIPTIONS_PER_KEY {
            slots.push(registry.try_acquire(&t).expect("within the cap"));
        }
        assert!(registry.try_acquire(&t).is_none(), "fifth is rejected");
        // Another key has its own independent budget.
        let other = key("other");
        assert!(registry.try_acquire(&other).is_some());

        drop(slots);
        assert!(
            registry.try_acquire(&t).is_some(),
            "released slots free budget"
        );
    }

    #[test]
    fn an_errored_subscription_releases_its_slot() {
        let registry = Arc::new(SubscriptionRegistry::new());
        let t = key("one");
        drop(registry.try_acquire(&t));
        assert!(registry.try_acquire(&t).is_some());
    }
}
