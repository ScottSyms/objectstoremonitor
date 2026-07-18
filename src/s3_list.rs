use anyhow::{Context, Result};
use chrono::Utc;
use hmac::{Hmac, Mac};
use object_store::path::Path;
use object_store::ObjectMeta;
use sha2::{Digest, Sha256};
use std::time::Duration;

type HmacSha256 = Hmac<Sha256>;

fn sha256_hex(data: &[u8]) -> String {
    let hash = Sha256::digest(data);
    hash.iter().map(|b| format!("{:02x}", b)).collect()
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC key");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn hex_mac(key: &[u8], data: &[u8]) -> String {
    hmac(key, data).iter().map(|b| format!("{:02x}", b)).collect()
}

fn signing_key(secret: &str, date_stamp: &str, region: &str) -> Vec<u8> {
    let k = hmac(&[b"AWS4", secret.as_bytes()].concat(), date_stamp.as_bytes());
    let k = hmac(&k, region.as_bytes());
    let k = hmac(&k, b"s3");
    hmac(&k, b"aws4_request")
}

#[derive(serde::Deserialize)]
struct ListBucketResult {
    #[serde(rename = "IsTruncated")]
    is_truncated: bool,
    #[serde(rename = "Contents", default)]
    contents: Vec<ListEntry>,
}

#[derive(serde::Deserialize, Clone)]
struct ListEntry {
    #[serde(rename = "Key")]
    key: String,
    #[serde(rename = "Size")]
    size: i64,
    #[serde(rename = "LastModified")]
    last_modified: String,
    #[serde(rename = "ETag")]
    e_tag: Option<String>,
}

pub struct S3Lister {
    client: reqwest::Client,
    host: String,
    bucket: String,
    region: String,
    key_id: String,
    secret: String,
    path_style: bool,
    use_https: bool,
    page_size: u32,
}

impl S3Lister {
    pub fn new(
        endpoint: &str,
        bucket: &str,
        region: &str,
        key_id: &str,
        secret: &str,
        path_style: bool,
        page_size: u32,
    ) -> Result<Self> {
        let (host, use_https) = parse_endpoint(endpoint);

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(120))
            .build()?;

        Ok(Self {
            client,
            host,
            bucket: bucket.to_string(),
            region: region.to_string(),
            key_id: key_id.to_string(),
            secret: secret.to_string(),
            path_style,
            use_https,
            page_size,
        })
    }

    fn scheme(&self) -> &str {
        if self.use_https { "https" } else { "http" }
    }

    fn request_host(&self) -> String {
        if self.path_style {
            self.host.clone()
        } else {
            format!("{}.{}", self.bucket, self.host)
        }
    }

    fn canonical_uri(&self) -> String {
        if self.path_style {
            format!("/{}", self.bucket)
        } else {
            "/".to_string()
        }
    }

    /// List parquet files under `prefix`.
    ///
    /// If `after_key` is `Some`, only objects lexicographically after that key
    /// are returned (incremental scan).  Returns the objects found and the key
    /// of the last object (for caching).
    pub async fn list_all_parquet(
        &self,
        prefix: &str,
        after_key: Option<&str>,
    ) -> Result<(Vec<ObjectMeta>, Option<String>)> {
        let mut objects = Vec::new();
        let mut start_after: Option<String> = after_key.map(|s| s.to_string());
        let max_keys = self.page_size;
        let mut last_seen_key: Option<String> = None;

        loop {
            let xml = self
                .list_page(prefix, start_after.as_deref(), max_keys)
                .await?;

            let result: ListBucketResult =
                quick_xml::de::from_str(&xml).context("Failed to parse S3 list response")?;

            for entry in &result.contents {
                if !entry.key.ends_with(".parquet") {
                    continue;
                }
                let location = Path::from(entry.key.as_str());
                let last_modified = chrono::DateTime::parse_from_rfc3339(&entry.last_modified)
                    .map(|dt| dt.to_utc())
                    .unwrap_or_default();
                let size = entry.size.max(0) as usize;

                objects.push(ObjectMeta {
                    location,
                    last_modified,
                    size,
                    e_tag: entry.e_tag.clone(),
                    version: None,
                });
            }

            if result.contents.is_empty() {
                break;
            }

            let page_last = result.contents.last().unwrap().key.clone();
            last_seen_key = Some(page_last.clone());

            if !result.is_truncated {
                break;
            }
            start_after = Some(page_last);
        }

        Ok((objects, last_seen_key))
    }

    async fn list_page(
        &self,
        prefix: &str,
        start_after: Option<&str>,
        max_keys: u32,
    ) -> Result<String> {
        let now = Utc::now();
        let timestamp = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let payload_hash = sha256_hex(b"");

        let mut params: Vec<(String, String)> = vec![
            ("list-type".into(), "2".into()),
            ("max-keys".into(), max_keys.to_string()),
            ("prefix".into(), uri_encode(prefix)),
        ];
        if let Some(after) = start_after {
            params.push(("start-after".into(), uri_encode(after)));
        }
        params.sort_by(|a, b| a.0.cmp(&b.0));

        let canonical_querystring: String = params
            .iter()
            .map(|(k, v)| format!("{}={}", k, v))
            .collect::<Vec<_>>()
            .join("&");

        let req_host = self.request_host();
        let canonical_uri = self.canonical_uri();
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";

        let canonical_headers = format!(
            "host:{}\nx-amz-content-sha256:{}\nx-amz-date:{}\n",
            req_host, payload_hash, timestamp
        );

        let canonical_request = format!(
            "GET\n{}\n{}\n{}\n{}\n{}",
            canonical_uri, canonical_querystring, canonical_headers, signed_headers, payload_hash
        );

        let algorithm = "AWS4-HMAC-SHA256";
        let credential_scope =
            format!("{}/{}/{}/aws4_request", date_stamp, self.region, "s3");
        let string_to_sign = format!(
            "{}\n{}\n{}\n{}",
            algorithm,
            timestamp,
            credential_scope,
            sha256_hex(canonical_request.as_bytes())
        );

        let s_key = signing_key(&self.secret, &date_stamp, &self.region);
        let signature = hex_mac(&s_key, string_to_sign.as_bytes());

        let authorization = format!(
            "{} Credential={}/{}, SignedHeaders={}, Signature={}",
            algorithm, self.key_id, credential_scope, signed_headers, signature
        );

        let url = format!(
            "{}://{}{}?{}",
            self.scheme(),
            req_host,
            canonical_uri,
            canonical_querystring
        );

        tracing::debug!(
            "S3 list page: url={url} canonical_request={canonical_request:?} string_to_sign={string_to_sign:?} signature={signature}"
        );

        let resp = self
            .client
            .get(&url)
            .header("x-amz-content-sha256", &payload_hash)
            .header("x-amz-date", &timestamp)
            .header("authorization", &authorization)
            .send()
            .await
            .context("S3 list request failed")?;

        let status = resp.status();
        let body = resp.text().await?;

        if !status.is_success() {
            anyhow::bail!("S3 list request failed ({status}): {body}");
        }

        Ok(body)
    }
}

fn parse_endpoint(endpoint: &str) -> (String, bool) {
    if let Some(rest) = endpoint.strip_prefix("https://") {
        (rest.to_string(), true)
    } else if let Some(rest) = endpoint.strip_prefix("http://") {
        (rest.to_string(), false)
    } else {
        (endpoint.to_string(), false)
    }
}

fn uri_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'~' | b'.' => {
                out.push(b as char)
            }
            b' ' => out.push_str("%20"),
            b'*' => out.push_str("%2A"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}
