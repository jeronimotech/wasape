//! Paces the queries for profile pictures. WhatsApp blocks accounts that ask
//! for many at once, so each number asks one at a time, with a pause between
//! them, and stops for a while when WhatsApp says it is too much.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, OwnedMutexGuard, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

/// Requests that may wait for their turn, per number.
const WAITING: usize = 20;
const MIN_GAP_MS: u64 = 500;
const MAX_GAP_MS: u64 = 1_000;
/// How long to ask for nothing after WhatsApp refused.
const PAUSE: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    /// Too many requests are waiting already.
    Full,
    /// WhatsApp asked us to slow down; seconds left.
    Paused(u64),
}

#[derive(Default)]
struct State {
    next: Option<Instant>,
    paused_until: Option<Instant>,
}

struct Gate {
    places: Arc<Semaphore>,
    state: Arc<Mutex<State>>,
}

/// One gate per number. A number runs in a single node, so it is enough to
/// keep them in memory.
#[derive(Clone, Default)]
pub struct Pacer(Arc<Mutex<HashMap<String, Gate>>>);

/// The turn to ask; the next one starts when it is dropped.
pub struct Turn {
    state: OwnedMutexGuard<State>,
    _place: OwnedSemaphorePermit,
}

impl Pacer {
    /// Waits for `instance`'s turn to ask.
    pub async fn turn(&self, instance: &str) -> Result<Turn, Busy> {
        let (places, state) = {
            let mut gates = self.0.lock().await;
            let g = gates.entry(instance.to_owned()).or_insert_with(|| Gate {
                places: Arc::new(Semaphore::new(WAITING)),
                state: Arc::default(),
            });
            (g.places.clone(), g.state.clone())
        };
        let place = places.try_acquire_owned().map_err(|_| Busy::Full)?;
        let mut state = state.lock_owned().await;
        if let Some(until) = state.paused_until {
            let left = until.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                return Err(Busy::Paused(left.as_secs().max(1)));
            }
            state.paused_until = None;
        }
        if let Some(next) = state.next {
            tokio::time::sleep_until(next).await;
        }
        // From when it is asked, so a request dropped halfway also counts.
        let gap = MIN_GAP_MS + rand::random::<u64>() % (MAX_GAP_MS - MIN_GAP_MS + 1);
        state.next = Some(Instant::now() + Duration::from_millis(gap));
        Ok(Turn {
            state,
            _place: place,
        })
    }

    pub async fn forget(&self, instance: &str) {
        self.0.lock().await.remove(instance);
    }
}

impl Turn {
    /// WhatsApp said it is too much: nobody asks for a while.
    pub fn pause(&mut self) -> u64 {
        self.state.paused_until = Some(Instant::now() + PAUSE);
        PAUSE.as_secs()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn asks_one_at_a_time_with_pauses() {
        let p = Pacer::default();
        let start = Instant::now();
        drop(p.turn("a").await.unwrap());
        assert_eq!(start.elapsed(), Duration::ZERO);
        // Another number does not wait for this one.
        drop(p.turn("b").await.unwrap());
        assert_eq!(start.elapsed(), Duration::ZERO);
        for _ in 0..4 {
            drop(p.turn("a").await.unwrap());
        }
        let took = start.elapsed();
        assert!(took >= Duration::from_secs(2) && took <= Duration::from_millis(4_100));
    }

    #[tokio::test(start_paused = true)]
    async fn turns_away_a_crowd_and_pauses() {
        let p = Pacer::default();
        let mut first = p.turn("a").await.unwrap();
        let waiting: Vec<_> = (0..WAITING - 1)
            .map(|_| {
                let p = p.clone();
                tokio::spawn(async move { p.turn("a").await.map(drop) })
            })
            .collect();
        tokio::task::yield_now().await;
        assert_eq!(p.turn("a").await.err(), Some(Busy::Full));
        // Those who waited are told too, without asking WhatsApp.
        first.pause();
        drop(first);
        for w in waiting {
            assert!(matches!(w.await.unwrap(), Err(Busy::Paused(_))));
        }
        tokio::time::advance(PAUSE).await;
        assert!(p.turn("a").await.is_ok());
    }
}
