use std::collections::HashMap;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime};

use regex::Regex;
use reqwest::StatusCode;
use reqwest::Url;
use reqwest::blocking::{Client, Response};
use reqwest::header::{CONTENT_RANGE, RANGE, RETRY_AFTER};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use thiserror::Error;

use crate::paths::{manifest_path, partial_path, temporary_path};

const DEFAULT_BASE_URL: &str = "https://dumps.wikimedia.org/zhwiki/";
const ARTICLES_JOB: &str = "articlesdumprecombine";
const ARTICLES_SUFFIX: &str = "-pages-articles.xml.bz2";

#[derive(Debug, Clone, Copy)]
pub struct HttpPolicy {
    pub max_attempts: usize,
    pub base_delay: Duration,
    pub max_delay: Duration,
}

impl Default for HttpPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 5,
            base_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(60),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DumpFile {
    pub date: String,
    pub url: String,
    pub size: u64,
    pub sha1: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DownloadManifest {
    pub date: String,
    pub url: String,
    pub size: u64,
    pub sha1: String,
    pub downloaded_at: String,
}

#[derive(Debug)]
pub struct Downloader {
    client: Client,
    base_url: Url,
    policy: HttpPolicy,
}

#[derive(Debug, Error)]
pub enum DownloadError {
    #[error("contact must be a non-empty email address, URL, or Wikimedia user reference")]
    InvalidContact,
    #[error("dump date must contain exactly eight ASCII digits (YYYYMMDD): {0:?}")]
    InvalidDate(String),
    #[error("invalid URL: {0}")]
    Url(#[from] url::ParseError),
    #[error("failed to construct the HTTP client: {0}")]
    Client(#[source] reqwest::Error),
    #[error("HTTP request failed for {url}: {source}")]
    Request {
        url: String,
        #[source]
        source: reqwest::Error,
    },
    #[error("HTTP {status} from {url}")]
    HttpStatus { url: String, status: StatusCode },
    #[error("failed to read HTTP body from {url}: {source}")]
    ResponseBody {
        url: String,
        #[source]
        source: reqwest::Error,
    },
    #[error("invalid dump index: {0}")]
    InvalidIndex(String),
    #[error("no completed pages-articles dump was found")]
    NoCompletedDump,
    #[error("dump {date} is not a completed pages-articles dump")]
    IncompleteDump { date: String },
    #[error("invalid dump status JSON: {0}")]
    StatusJson(#[from] serde_json::Error),
    #[error("I/O error for {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("server returned an invalid Content-Range {value:?}; expected byte {expected_start}")]
    InvalidContentRange {
        value: Option<String>,
        expected_start: u64,
    },
    #[error("downloaded file has {actual} bytes; expected {expected}")]
    SizeMismatch { expected: u64, actual: u64 },
    #[error("SHA-1 mismatch for {path}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        path: PathBuf,
        expected: String,
        actual: String,
    },
    #[error("existing final file failed validation and was left untouched: {0}")]
    InvalidExistingFile(PathBuf),
}

#[derive(Debug, Deserialize)]
struct DumpStatus {
    jobs: HashMap<String, DumpJob>,
}

#[derive(Debug, Deserialize)]
struct DumpJob {
    status: String,
    files: HashMap<String, DumpStatusFile>,
}

#[derive(Debug, Deserialize)]
struct DumpStatusFile {
    size: u64,
    url: String,
    sha1: String,
}

impl Downloader {
    pub fn new(contact: &str) -> Result<Self, DownloadError> {
        Self::with_base_url(contact, DEFAULT_BASE_URL, HttpPolicy::default())
    }

    /// Construct a downloader with a configured client
    pub fn with_base_url(
        contact: &str,
        base_url: &str,
        policy: HttpPolicy,
    ) -> Result<Self, DownloadError> {
        if contact.trim().is_empty() || contact.contains(['\r', '\n']) {
            return Err(DownloadError::InvalidContact);
        }
        if policy.max_attempts == 0 {
            return Err(DownloadError::InvalidIndex(
                "HTTP max_attempts must be at least one".to_owned(),
            ));
        }

        let user_agent = format!(
            "hanzi-frequency/{} ({})",
            env!("CARGO_PKG_VERSION"),
            contact.trim()
        );
        let client = Client::builder()
            .user_agent(user_agent)
            .pool_max_idle_per_host(1)
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .map_err(DownloadError::Client)?;

        Ok(Self {
            client,
            base_url: Url::parse(base_url)?,
            policy,
        })
    }

    /// Find the dump file for the specified date, if none is specified get the URL for the latest dump file
    pub fn resolve(&self, date: Option<&str>) -> Result<DumpFile, DownloadError> {
        if let Some(date) = date {
            validate_date(date)?;
            return self
                .dump_for_date(date)?
                .ok_or_else(|| DownloadError::IncompleteDump {
                    date: date.to_owned(),
                });
        }

        let response = self.get_with_retry(self.base_url.clone(), None)?;
        let index = response
            .text()
            .map_err(|source| DownloadError::ResponseBody {
                url: self.base_url.to_string(),
                source,
            })?;
        let mut dates = parse_dump_dates(&index)?;
        dates.sort_unstable_by(|left, right| right.cmp(left));

        for date in dates {
            match self.dump_for_date(&date) {
                Ok(Some(dump)) => return Ok(dump),
                Ok(None) => {}
                Err(DownloadError::HttpStatus {
                    status: StatusCode::NOT_FOUND,
                    ..
                }) => {}
                Err(error) => return Err(error),
            }
        }
        Err(DownloadError::NoCompletedDump)
    }

    /// Download the specified dump file
    pub fn download(&self, dump: &DumpFile, cache_dir: &Path) -> Result<PathBuf, DownloadError> {
        fs::create_dir_all(cache_dir).map_err(|source| io_error(cache_dir, source))?;
        let url = Url::parse(&dump.url)?;
        let target_path = target_path_for_url(cache_dir, &url)?;

        // return if file is already downloaded
        if target_path.exists() {
            if validate_file(&target_path, dump).is_ok() {
                self.write_manifest(&target_path, dump)?;
                return Ok(target_path);
            }
            return Err(DownloadError::InvalidExistingFile(target_path));
        }

        // download the file
        let partial_path = partial_path(&target_path);
        self.transfer(&url, dump, &partial_path)?;
        validate_file(&partial_path, dump)?;
        fs::rename(&partial_path, &target_path).map_err(|source| io_error(&target_path, source))?;
        self.write_manifest(&target_path, dump)?;
        Ok(target_path)
    }

    /// Try to find a WikiMedia dump for the given date
    fn dump_for_date(&self, date: &str) -> Result<Option<DumpFile>, DownloadError> {
        let status_url = self.base_url.join(&format!("{date}/dumpstatus.json"))?;
        let response = self.get_with_retry(status_url.clone(), None)?;
        let status = response
            .json::<DumpStatus>()
            .map_err(DownloadError::Client)?;
        let Some(job) = status.jobs.get(ARTICLES_JOB) else {
            return Ok(None);
        };
        if job.status != "done" {
            return Ok(None);
        }
        let Some((_, file)) = job
            .files
            .iter()
            .find(|(name, _)| name.ends_with(ARTICLES_SUFFIX))
        else {
            return Ok(None);
        };

        Ok(Some(DumpFile {
            date: date.to_owned(),
            url: self.base_url.join(&file.url)?.to_string(),
            size: file.size,
            sha1: file.sha1.to_ascii_lowercase(),
        }))
    }

    /// Download the Wikimedia dump file to the partial_path
    fn transfer(
        &self,
        url: &Url,
        dump: &DumpFile,
        partial_path: &Path,
    ) -> Result<(), DownloadError> {
        // If the file is already partially downloaded but larger than expected, treat it as invalid and redownload
        if partial_path.exists() {
            let length = file_length(partial_path)?;
            if length > dump.size
                || (length == dump.size && validate_file(partial_path, dump).is_err())
            {
                File::create(partial_path).map_err(|source| io_error(partial_path, source))?;
            }
        }

        for body_attempt in 0..self.policy.max_attempts {
            let existing_size = fs::metadata(partial_path).map_or(0, |metadata| metadata.len());
            if existing_size == dump.size {
                return Ok(());
            }

            let mut response =
                self.get_with_retry(url.clone(), (existing_size > 0).then_some(existing_size))?;
            let append = if existing_size == 0 {
                false
            } else if response.status() == StatusCode::PARTIAL_CONTENT {
                validate_content_range(&response, existing_size)?;
                true
            } else {
                false
            };

            match copy_to_file(&mut response, partial_path, append) {
                Ok(actual_size) => {
                    if actual_size == dump.size {
                        return Ok(());
                    }
                    if actual_size > dump.size {
                        return Err(DownloadError::SizeMismatch {
                            expected: dump.size,
                            actual: actual_size,
                        });
                    }
                }
                Err(_source) if body_attempt + 1 < self.policy.max_attempts => {
                    self.sleep_backoff(body_attempt, None);
                    continue;
                }
                Err(source) => return Err(source),
            }
        }

        Err(DownloadError::SizeMismatch {
            expected: dump.size,
            actual: file_length(partial_path)?,
        })
    }

    /// Download the file from the URL with retries and backoff
    fn get_with_retry(
        &self,
        url: Url,
        range_start: Option<u64>,
    ) -> Result<Response, DownloadError> {
        for attempt in 0..self.policy.max_attempts {
            let mut request = self.client.get(url.clone());
            if let Some(start) = range_start {
                request = request.header(RANGE, format!("bytes={start}-"));
            }

            match request.send() {
                Ok(response) if response.status().is_success() => return Ok(response),
                Ok(response)
                    if is_transient_status(response.status())
                        && attempt + 1 < self.policy.max_attempts =>
                {
                    let retry_after = response
                        .headers()
                        .get(RETRY_AFTER)
                        .and_then(parse_retry_after);
                    self.sleep_backoff(attempt, retry_after);
                }
                Ok(response) => {
                    return Err(DownloadError::HttpStatus {
                        url: url.to_string(),
                        status: response.status(),
                    });
                }
                Err(_source) if attempt + 1 < self.policy.max_attempts => {
                    self.sleep_backoff(attempt, None);
                }
                Err(source) => {
                    return Err(DownloadError::Request {
                        url: url.to_string(),
                        source,
                    });
                }
            }
        }
        unreachable!("max_attempts is validated as non-zero")
    }

    fn sleep_backoff(&self, attempt: usize, retry_after: Option<Duration>) {
        let multiplier = 2_u32.saturating_pow(attempt.min(31) as u32);
        let exponential = self
            .policy
            .base_delay
            .saturating_mul(multiplier)
            .min(self.policy.max_delay);
        thread::sleep(retry_after.unwrap_or(exponential));
    }

    fn write_manifest(&self, path: &Path, dump: &DumpFile) -> Result<(), DownloadError> {
        let manifest = DownloadManifest {
            date: dump.date.clone(),
            url: dump.url.clone(),
            size: dump.size,
            sha1: dump.sha1.clone(),
            downloaded_at: jiff::Timestamp::now().to_string(),
        };
        let manifest_path = manifest_path(path);
        let bytes = serde_json::to_vec_pretty(&manifest)?;
        write_atomic(&manifest_path, &bytes)
    }
}

pub fn load_manifest(dump_path: &Path) -> Result<Option<DownloadManifest>, DownloadError> {
    let path = manifest_path(dump_path);
    match fs::read(&path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(io_error(&path, source)),
    }
}

pub fn sha1_file(path: &Path) -> Result<String, DownloadError> {
    let mut file = File::open(path).map_err(|source| io_error(path, source))?;
    let mut hasher = Sha1::new();
    let mut buffer = [0_u8; 1024 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|source| io_error(path, source))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn target_path_for_url(cache_dir: &Path, url: &Url) -> Result<PathBuf, DownloadError> {
    let filename = url
        .path_segments()
        .and_then(Iterator::last)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| DownloadError::InvalidIndex(format!("no filename in {}", url)))?;
    Ok(cache_dir.join(filename))
}

fn validate_file(path: &Path, dump: &DumpFile) -> Result<(), DownloadError> {
    let actual_size = fs::metadata(path)
        .map_err(|source| io_error(path, source))?
        .len();
    if actual_size != dump.size {
        return Err(DownloadError::SizeMismatch {
            expected: dump.size,
            actual: actual_size,
        });
    }
    let actual_sha1 = sha1_file(path)?;
    if !actual_sha1.eq_ignore_ascii_case(&dump.sha1) {
        return Err(DownloadError::ChecksumMismatch {
            path: path.to_owned(),
            expected: dump.sha1.clone(),
            actual: actual_sha1,
        });
    }
    Ok(())
}

fn validate_content_range(response: &Response, expected_start: u64) -> Result<(), DownloadError> {
    let value = response
        .headers()
        .get(CONTENT_RANGE)
        .and_then(|header| header.to_str().ok())
        .map(str::to_owned);
    let valid = value.as_deref().is_some_and(|range| {
        range
            .strip_prefix("bytes ")
            .and_then(|range| range.split_once('-'))
            .and_then(|(start, _)| start.parse::<u64>().ok())
            == Some(expected_start)
    });
    if valid {
        Ok(())
    } else {
        Err(DownloadError::InvalidContentRange {
            value,
            expected_start,
        })
    }
}

fn parse_dump_dates(index: &str) -> Result<Vec<String>, DownloadError> {
    let regex = Regex::new(r#"href="([0-9]{8})/""#)
        .map_err(|error| DownloadError::InvalidIndex(error.to_string()))?;
    let mut dates = regex
        .captures_iter(index)
        .map(|capture| capture[1].to_owned())
        .collect::<Vec<_>>();
    dates.sort_unstable();
    dates.dedup();
    if dates.is_empty() {
        return Err(DownloadError::InvalidIndex(
            "index contained no dated dump directories".to_owned(),
        ));
    }
    Ok(dates)
}

fn validate_date(date: &str) -> Result<(), DownloadError> {
    if date.len() == 8 && date.bytes().all(|byte| byte.is_ascii_digit()) {
        Ok(())
    } else {
        Err(DownloadError::InvalidDate(date.to_owned()))
    }
}

fn is_transient_status(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::REQUEST_TIMEOUT
            | StatusCode::TOO_MANY_REQUESTS
            | StatusCode::BAD_GATEWAY
            | StatusCode::SERVICE_UNAVAILABLE
            | StatusCode::GATEWAY_TIMEOUT
    )
}

fn parse_retry_after(value: &reqwest::header::HeaderValue) -> Option<Duration> {
    let value = value.to_str().ok()?;
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let retry_at = httpdate::parse_http_date(value).ok()?;
    retry_at.duration_since(SystemTime::now()).ok()
}

/// Copy the response to file, returning the new file length
fn copy_to_file(
    response: &mut Response,
    partial_path: &Path,
    append: bool,
) -> Result<u64, DownloadError> {
    let mut file = if append {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(partial_path)
    } else {
        File::create(partial_path)
    }
    .map_err(|source| io_error(partial_path, source))?;

    match io::copy(response, &mut file) {
        Ok(_) => {
            file.flush()
                .map_err(|source| io_error(partial_path, source))?;
            get_length(file.metadata(), partial_path)
        }
        Err(source) => Err(io_error(partial_path, source)),
    }
}

fn write_atomic(path: &Path, contents: &[u8]) -> Result<(), DownloadError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| io_error(parent, source))?;
    }
    let temporary = temporary_path(path);
    let mut file = File::create(&temporary).map_err(|source| io_error(&temporary, source))?;
    file.write_all(contents)
        .map_err(|source| io_error(&temporary, source))?;
    file.flush()
        .map_err(|source| io_error(&temporary, source))?;
    fs::rename(&temporary, path).map_err(|source| io_error(path, source))
}

fn file_length(path: &Path) -> Result<u64, DownloadError> {
    get_length(fs::metadata(path), path)
}

fn get_length(metadata: io::Result<Metadata>, path: &Path) -> Result<u64, DownloadError> {
    match metadata {
        Ok(metadata) => Ok(metadata.len()),
        Err(err) => Err(io_error(path, err)),
    }
}

fn io_error(path: impl Into<PathBuf>, source: io::Error) -> DownloadError {
    DownloadError::Io {
        path: path.into(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_deduplicates_dump_dates() {
        let index =
            r#"<a href="20260101/">x</a><a href="20260201/">y</a><a href="20260101/">x</a>"#;
        assert_eq!(parse_dump_dates(index).unwrap(), ["20260101", "20260201"]);
    }

    #[test]
    fn rejects_an_invalid_date() {
        assert!(matches!(
            validate_date("latest"),
            Err(DownloadError::InvalidDate(_))
        ));
    }

    #[test]
    fn parses_both_retry_after_forms() {
        assert_eq!(
            parse_retry_after(&reqwest::header::HeaderValue::from_static("7")),
            Some(Duration::from_secs(7))
        );
        let past = reqwest::header::HeaderValue::from_static("Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(parse_retry_after(&past), None);
    }
}
