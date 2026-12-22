//! Bounded concurrency pools and Rayon helpers mirroring `backend/app/parallel_runner.py`.
//!
//! Uses `tokio::sync::Semaphore` for bounded async fan-out (`io_semaphore`, `cpu_semaphore`,
//! `search_semaphore(12)`), `tokio::task::spawn_blocking` for blocking I/O / OS / CPU work,
//! and `rayon` for data-parallel CPU iteration without starving interactive request handlers.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, OnceLock};

use rayon::prelude::*;
use tokio::sync::Semaphore;

fn hardware_cpus() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
}

/// Exact worker limit parity with Python `parallel_runner.py`:
/// `_MAX_PROCESS_WORKERS = max(2, min(8, cpu_count))`
/// `_MAX_IO_WORKERS = max(4, min(16, cpu_count * 2))`
pub fn max_process_workers() -> usize {
    hardware_cpus().clamp(2, 8)
}

pub fn max_io_workers() -> usize {
    (hardware_cpus() * 2).clamp(4, 16)
}

pub const SEARCH_POOL_WORKERS: usize = 12;

static IO_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();
static CPU_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();
static SEARCH_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

pub fn io_semaphore() -> Arc<Semaphore> {
    IO_SEMAPHORE
        .get_or_init(|| Arc::new(Semaphore::new(max_io_workers())))
        .clone()
}

pub fn cpu_semaphore() -> Arc<Semaphore> {
    CPU_SEMAPHORE
        .get_or_init(|| Arc::new(Semaphore::new(max_process_workers())))
        .clone()
}

/// Dedicated bounded semaphore (`12` permits) for external web searches so slow scrapers
/// never starve diagram loading, room coding, or interactive API handlers.
pub fn search_semaphore() -> Arc<Semaphore> {
    SEARCH_SEMAPHORE
        .get_or_init(|| Arc::new(Semaphore::new(SEARCH_POOL_WORKERS)))
        .clone()
}

/// Return worker counts matching Python `get_worker_counts()`.
pub fn get_worker_counts() -> HashMap<&'static str, usize> {
    let mut map = HashMap::with_capacity(4);
    map.insert("cpu_count", hardware_cpus());
    map.insert("process_workers", max_process_workers());
    map.insert("io_workers", max_io_workers());
    map.insert("search_workers", SEARCH_POOL_WORKERS);
    map
}

/// Map `fn` across `items` using Rayon when `items.len() >= min_parallel_items`.
pub fn map_multiprocess<T, R, F>(items: Vec<T>, min_parallel_items: usize, f: F) -> Vec<R>
where
    T: Send,
    R: Send,
    F: Fn(T) -> R + Sync + Send,
{
    if items.is_empty() {
        return Vec::new();
    }
    if items.len() < min_parallel_items {
        return items.into_iter().map(f).collect();
    }
    items.into_par_iter().map(f).collect()
}

/// Execute a blocking CPU-bound closure on Tokio's blocking pool bounded by `cpu_semaphore()`.
pub async fn run_in_cpu_pool<F, R>(f: F) -> anyhow::Result<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let _permit = cpu_semaphore().acquire_owned().await?;
    let res = tokio::task::spawn_blocking(f).await?;
    Ok(res)
}

/// Execute a blocking I/O closure on Tokio's blocking pool bounded by `io_semaphore()`.
pub async fn run_in_io_pool<F, R>(f: F) -> anyhow::Result<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let _permit = io_semaphore().acquire_owned().await?;
    let res = tokio::task::spawn_blocking(f).await?;
    Ok(res)
}

/// Execute an async network/search future bounded by the isolated `search_semaphore(12)`.
pub async fn run_in_search_pool<Fut, R>(fut: Fut) -> anyhow::Result<R>
where
    Fut: Future<Output = R>,
{
    let _permit = search_semaphore().acquire_owned().await?;
    Ok(fut.await)
}

/// Execute a blocking web/search closure bounded by `search_semaphore(12)`.
pub async fn run_blocking_in_search_pool<F, R>(f: F) -> anyhow::Result<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let _permit = search_semaphore().acquire_owned().await?;
    let res = tokio::task::spawn_blocking(f).await?;
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_counts_and_rayon_map() {
        let counts = get_worker_counts();
        assert!(*counts.get("process_workers").unwrap() >= 2);
        assert!(*counts.get("io_workers").unwrap() >= 4);
        assert_eq!(*counts.get("search_workers").unwrap(), 12);

        let doubled = map_multiprocess(vec![1_i32, 2, 3, 4, 5], 4, |x| x * 2);
        assert_eq!(doubled, vec![2, 4, 6, 8, 10]);

        let small = map_multiprocess(vec![10_i32, 20], 4, |x| x + 1);
        assert_eq!(small, vec![11, 21]);
    }

    #[tokio::test]
    async fn semaphores_bound_and_complete() {
        let a = run_in_cpu_pool(|| 21 * 2).await.unwrap();
        let b = run_in_io_pool(|| "ok".to_string()).await.unwrap();
        let c = run_in_search_pool(async { 99_usize }).await.unwrap();
        assert_eq!(a, 42);
        assert_eq!(b, "ok");
        assert_eq!(c, 99);
    }
}
