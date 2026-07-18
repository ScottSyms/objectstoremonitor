use crate::app::{AppState, Phase};
use crate::cache::ScanCache;
use crate::config::Config;
use crate::s3_list::S3Lister;
use anyhow::Result;
use object_store::{ObjectMeta, ObjectStore};
use parquet::arrow::async_reader::{AsyncFileReader, ParquetObjectReader};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{RwLock, Semaphore};

fn normalize_endpoint(endpoint: &str, use_ssl: bool) -> String {
    if endpoint.contains("://") {
        endpoint.to_string()
    } else {
        let scheme = if use_ssl { "https" } else { "http" };
        format!("{scheme}://{endpoint}")
    }
}

pub async fn count_rows(store: &Arc<dyn ObjectStore>, meta: &ObjectMeta) -> Result<i64> {
    let mut reader = ParquetObjectReader::new(Arc::clone(store), meta.clone());
    let metadata = reader.get_metadata().await?;
    Ok(metadata.file_metadata().num_rows())
}

async fn count_rows_with_retry(
    store: &Arc<dyn ObjectStore>,
    meta: &ObjectMeta,
    max_retries: u32,
) -> Result<i64> {
    let mut last_err = None;
    for attempt in 0..=max_retries {
        match count_rows(store, meta).await {
            Ok(rows) => return Ok(rows),
            Err(e) => {
                last_err = Some(e);
                if attempt < max_retries {
                    tokio::time::sleep(Duration::from_millis(200 * 2u64.pow(attempt))).await;
                }
            }
        }
    }
    Err(last_err.unwrap())
}

pub fn build_store(
    config: &Config,
    bucket: &str,
    region: &str,
) -> Result<Arc<dyn ObjectStore>> {
    let endpoint = normalize_endpoint(&config.endpoint, config.use_ssl);

    use object_store::aws::AmazonS3Builder;
    let store = AmazonS3Builder::new()
        .with_bucket_name(bucket)
        .with_region(region)
        .with_endpoint(endpoint)
        .with_access_key_id(&config.key_id)
        .with_secret_access_key(&config.secret)
        .with_allow_http(!config.use_ssl)
        .with_virtual_hosted_style_request(config.url_style == "virtual")
        .build()?;

    Ok(Arc::new(store))
}

pub fn build_lister(
    config: &Config,
    bucket: &str,
    region: &str,
    page_size: u32,
) -> Result<S3Lister> {
    S3Lister::new(
        &config.endpoint,
        bucket,
        region,
        &config.key_id,
        &config.secret,
        config.url_style != "virtual",
        page_size,
    )
}

pub async fn scanner_loop(
    state: Arc<RwLock<AppState>>,
    store: Arc<dyn ObjectStore>,
    lister: S3Lister,
    bucket: String,
    prefix: String,
    interval: Duration,
    concurrency: usize,
) {
    let mut cache = ScanCache::load(&bucket, &prefix).unwrap_or_else(|_| {
        tracing::info!("No cache found, starting fresh full scan");
        ScanCache::new(&bucket, &prefix)
    });

    let mut cycle: u64 = 0;

    loop {
        cycle += 1;

        let start = Instant::now();
        let is_incremental = cache.last_key.is_some();

        {
            let mut s = state.write().await;
            s.current_cycle = cycle;
            s.phase = Phase::Listing;
            s.total_files_found = 0;
            s.files_processed = 0;
            s.rows_found = 0;
            s.error_count = 0;
            s.cycle_start = start;
            s.files_remaining = 0;
            s.is_incremental = is_incremental;
            s.cached_rows = cache.total_rows;
            s.cached_files = cache.total_files;
        }

        let (metas, last_key) = match lister
            .list_all_parquet(&prefix, cache.last_key.as_deref())
            .await
        {
            Ok(result) => result,
            Err(e) => {
                tracing::error!("Listing failed: {e}");
                let mut s = state.write().await;
                s.error_count += 1;
                s.phase = Phase::Idle;
                tokio::time::sleep(interval).await;
                continue;
            }
        };

        let total = metas.len();

        {
            let mut s = state.write().await;
            s.total_files_found = total as u64;
            s.files_remaining = total as u64;
            s.phase = Phase::Counting;
        }

        if total == 0 {
            let mut s = state.write().await;
            s.phase = Phase::Idle;
            s.files_processed = 0;
            s.files_remaining = 0;
            tokio::time::sleep(interval).await;
            continue;
        }

        let semaphore = Arc::new(Semaphore::new(concurrency));
        let mut handles = Vec::with_capacity(total);

        for meta in metas {
            let permit = Arc::clone(&semaphore).acquire_owned().await;
            let permit = match permit {
                Ok(p) => p,
                Err(_) => break,
            };

            let store = Arc::clone(&store);
            let app_state = Arc::clone(&state);

            handles.push(tokio::spawn(async move {
                let _permit = permit;
                match count_rows_with_retry(&store, &meta, 2).await {
                    Ok(rows) => {
                        let mut s = app_state.write().await;
                        s.files_processed += 1;
                        s.rows_found += rows as u64;
                        s.files_remaining = s.files_remaining.saturating_sub(1);
                    }
                    Err(e) => {
                        tracing::warn!("Failed to read {}: {e}", meta.location.as_ref());
                        let mut s = app_state.write().await;
                        s.error_count += 1;
                        s.files_processed += 1;
                        s.files_remaining = s.files_remaining.saturating_sub(1);
                    }
                }
            }));
        }

        for handle in handles {
            let _ = handle.await;
        }

        // update cache with results from this cycle
        let cycle_rows: u64 = {
            let s = state.read().await;
            s.rows_found
        };

        cache.merge_cycle(last_key, cycle_rows, total as u64);

        if let Err(e) = cache.save() {
            tracing::warn!("Failed to save scan cache: {e}");
        }

        {
            let mut s = state.write().await;
            s.phase = Phase::Idle;
            s.idle_start = Instant::now();
        }

        if interval > Duration::ZERO {
            tokio::time::sleep(interval).await;
        }
    }
}
