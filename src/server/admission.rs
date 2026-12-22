//! Only render jobs queue. Tile hits and callers joining a metatile bypass this pool.
use prometheus::{Histogram, HistogramOpts, IntCounter};
use std::{sync::Arc, time::Duration};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub(super) struct RenderPool {
    pub capacity: usize,
    workers: Arc<Semaphore>,
    waiting: Semaphore,
    limit: usize,
    timeout: Duration,
    pub rejected: IntCounter,
    pub delay: Histogram,
}

impl RenderPool {
    pub fn new(capacity: usize, limit: usize, timeout_ms: u64) -> Self {
        Self {
            capacity,
            workers: Arc::new(Semaphore::new(capacity)),
            waiting: Semaphore::new(limit),
            limit,
            timeout: Duration::from_millis(timeout_ms),
            rejected: IntCounter::new(
                "rustmap_render_rejections_total",
                "Jobs refused by the render pool.",
            )
            .unwrap(),
            delay: Histogram::with_opts(
                HistogramOpts::new(
                    "rustmap_render_queue_seconds",
                    "Wait for a busy render worker.",
                )
                .buckets(vec![0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0]),
            )
            .unwrap(),
        }
    }
    pub fn busy(&self) -> usize {
        self.capacity - self.workers.available_permits()
    }
    pub fn queued(&self) -> usize {
        self.limit - self.waiting.available_permits()
    }
    pub async fn acquire(&self) -> Option<OwnedSemaphorePermit> {
        if let Ok(worker) = self.workers.clone().try_acquire_owned() {
            return Some(worker);
        }
        if let Ok(_place) = self.waiting.try_acquire() {
            let _timer = self.delay.start_timer();
            if let Ok(Ok(worker)) =
                tokio::time::timeout(self.timeout, self.workers.clone().acquire_owned()).await
            {
                return Some(worker);
            }
        }
        self.rejected.inc();
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn queue_is_bounded_and_releases_places() {
        let pool = Arc::new(RenderPool::new(1, 1, 250));
        let first = pool.acquire().await.unwrap();
        let other = pool.clone();
        let waiting = tokio::spawn(async move { other.acquire().await });
        tokio::task::yield_now().await;
        assert_eq!(pool.queued(), 1);
        assert!(pool.acquire().await.is_none());
        drop(first);
        let second = waiting.await.unwrap().unwrap();
        assert_eq!(pool.queued(), 0);
        assert_eq!(pool.busy(), 1);
        drop(second);
        assert_eq!(pool.busy(), 0);
        assert_eq!(pool.rejected.get(), 1);
    }

    #[tokio::test]
    async fn timeout_and_legacy_fail_fast() {
        for limit in [0, 1] {
            let pool = RenderPool::new(1, limit, 5);
            let job = pool.acquire().await.unwrap();
            assert!(pool.acquire().await.is_none());
            assert_eq!(pool.queued(), 0);
            assert_eq!(pool.delay.get_sample_count(), limit as u64);
            drop(job);
            assert!(pool.acquire().await.is_some());
        }
    }
}
