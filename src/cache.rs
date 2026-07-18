use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Debug, Serialize, Deserialize)]
pub struct ScanCache {
    pub bucket: String,
    pub prefix: String,
    pub last_key: Option<String>,
    pub total_rows: u64,
    pub total_files: u64,
    completed_at_ms: u64,
}

impl ScanCache {
    pub fn new(bucket: &str, prefix: &str) -> Self {
        Self {
            bucket: bucket.to_string(),
            prefix: prefix.to_string(),
            last_key: None,
            total_rows: 0,
            total_files: 0,
            completed_at_ms: 0,
        }
    }

    pub fn load(bucket: &str, prefix: &str) -> Result<Self> {
        let path = cache_file_path(bucket, prefix);
        let data = std::fs::read_to_string(&path)
            .with_context(|| format!("Reading cache from {}", path.display()))?;
        let cache: ScanCache = serde_json::from_str(&data)
            .context("Parsing cache file")?;
        Ok(cache)
    }

    pub fn save(&self) -> Result<()> {
        let path = cache_file_path(&self.bucket, &self.prefix);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .context("Creating cache directory")?;
        }
        let data = serde_json::to_string_pretty(self)
            .context("Serializing cache")?;
        std::fs::write(&path, data)
            .with_context(|| format!("Writing cache to {}", path.display()))?;
        Ok(())
    }

    pub fn merge_cycle(&mut self, cycle_last_key: Option<String>, cycle_rows: u64, cycle_files: u64) {
        if let Some(key) = cycle_last_key {
            self.last_key = Some(key);
        }
        self.total_rows += cycle_rows;
        self.total_files += cycle_files;
        self.completed_at_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
    }
}

fn cache_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_CACHE_HOME") {
        PathBuf::from(dir).join("polarsquery")
    } else if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".cache").join("polarsquery")
    } else {
        PathBuf::from("/tmp").join("polarsquery-cache")
    }
}

fn cache_file_path(bucket: &str, prefix: &str) -> PathBuf {
    let key = format!("{}/{}", bucket, prefix);
    let hash = format!("{:x}", Sha256::digest(key.as_bytes()));
    cache_dir().join(format!("{}.json", hash))
}
