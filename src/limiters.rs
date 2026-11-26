//! Rate limiting helpers.

use std::time::{Duration, Instant};

use tokio::sync::Mutex;

/// Serialise requests with a minimum gap between them. Used for Crossref,
/// which throttles aggressively; OpenAlex gets a plain semaphore instead.
pub struct Pace {
    last: Mutex<Option<Instant>>,
    min: Duration,
}

impl Pace {
    pub fn new(min: Duration) -> Self {
        Self {
            last: Mutex::new(None),
            min,
        }
    }

    pub async fn wait(&self) {
        let mut last = self.last.lock().await;
        if let Some(t) = *last {
            let elapsed = t.elapsed();
            if elapsed < self.min {
                tokio::time::sleep(self.min - elapsed).await;
            }
        }
        *last = Some(Instant::now());
    }
}
