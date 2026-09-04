use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use hanzi_frequency::download::{DownloadError, Downloader, DumpFile, HttpPolicy};
use hanzi_frequency::paths::manifest_path;
use sha1::{Digest, Sha1};
use tempfile::TempDir;

#[derive(Debug)]
struct ResponseSpec {
    status: &'static str,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
    declared_length: Option<usize>,
}

impl ResponseSpec {
    fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: "200 OK",
            headers: Vec::new(),
            body: body.into(),
            declared_length: None,
        }
    }
}

struct MockServer {
    base_url: String,
    requests: Arc<Mutex<Vec<String>>>,
    thread: JoinHandle<()>,
}

impl MockServer {
    fn start(responses: Vec<ResponseSpec>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&requests);
        let thread = thread::spawn(move || {
            for response in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let request = read_request(&mut stream);
                captured.lock().unwrap().push(request);
                write_response(&mut stream, response);
            }
        });
        Self {
            base_url: format!("http://{address}/zhwiki/"),
            requests,
            thread,
        }
    }

    fn finish(self) -> Vec<String> {
        self.thread.join().unwrap();
        Arc::try_unwrap(self.requests)
            .unwrap()
            .into_inner()
            .unwrap()
    }
}

fn read_request(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 1024];
    loop {
        let read = stream.read(&mut buffer).unwrap();
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..read]);
        if bytes.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8(bytes).unwrap()
}

fn write_response(stream: &mut TcpStream, response: ResponseSpec) {
    let length = response.declared_length.unwrap_or(response.body.len());
    write!(
        stream,
        "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        response.status, length
    )
    .unwrap();
    for (name, value) in response.headers {
        write!(stream, "{name}: {value}\r\n").unwrap();
    }
    write!(stream, "\r\n").unwrap();
    stream.write_all(&response.body).unwrap();
    stream.flush().unwrap();
}

fn policy(max_attempts: usize) -> HttpPolicy {
    HttpPolicy {
        max_attempts,
        base_delay: Duration::ZERO,
        max_delay: Duration::ZERO,
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha1::digest(bytes))
}

fn dump(url: String, body: &[u8]) -> DumpFile {
    DumpFile {
        date: "20260901".to_owned(),
        url,
        size: body.len() as u64,
        sha1: digest(body),
    }
}

fn partial_path(final_path: &Path) -> PathBuf {
    let mut path = OsString::from(final_path);
    path.push(".part");
    PathBuf::from(path)
}

#[test]
fn resolves_latest_completed_dump_downloads_and_writes_provenance() {
    let body = b"article dump";
    let checksum = digest(body);
    let index = br#"<a href="20260801/">old</a><a href="20260901/">new</a>"#.to_vec();
    let status = format!(
        r#"{{"jobs":{{"articlesdumprecombine":{{"status":"done","files":{{"zhwiki-20260901-pages-articles.xml.bz2":{{"size":{},"url":"/zhwiki/20260901/zhwiki-20260901-pages-articles.xml.bz2","sha1":"{}"}}}}}}}}}}"#,
        body.len(),
        checksum
    );
    let server = MockServer::start(vec![
        ResponseSpec::ok(index),
        ResponseSpec::ok(status),
        ResponseSpec::ok(body.to_vec()),
    ]);
    let cache = TempDir::new().unwrap();
    let downloader =
        Downloader::with_base_url("tests@example.com", &server.base_url, policy(2)).unwrap();

    let resolved = downloader.resolve(None).unwrap();
    assert_eq!(resolved.date, "20260901");
    let path = downloader.download(&resolved, cache.path()).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), body);
    assert!(manifest_path(&path).exists());
    assert!(!partial_path(&path).exists());

    let requests = server.finish();
    assert_eq!(requests.len(), 3);
    assert!(requests[0].starts_with("GET /zhwiki/ HTTP/1.1"));
    assert!(requests[1].starts_with("GET /zhwiki/20260901/dumpstatus.json HTTP/1.1"));
    assert!(
        requests[2]
            .contains("GET /zhwiki/20260901/zhwiki-20260901-pages-articles.xml.bz2 HTTP/1.1")
    );
    assert!(requests.iter().all(|request| {
        request
            .to_ascii_lowercase()
            .contains("user-agent: hanzi-frequency/0.1.0 (tests@example.com)")
    }));
}

#[test]
fn skips_newer_directories_until_the_articles_job_is_complete() {
    let body = b"old complete dump";
    let checksum = digest(body);
    let index = br#"<a href="20260801/">old</a><a href="20260901/">new</a>"#.to_vec();
    let running = br#"{"jobs":{"articlesdumprecombine":{"status":"waiting","files":{}}}}"#;
    let complete = format!(
        r#"{{"jobs":{{"articlesdumprecombine":{{"status":"done","files":{{"zhwiki-20260801-pages-articles.xml.bz2":{{"size":{},"url":"/zhwiki/20260801/zhwiki-20260801-pages-articles.xml.bz2","sha1":"{}"}}}}}}}}}}"#,
        body.len(),
        checksum
    );
    let server = MockServer::start(vec![
        ResponseSpec::ok(index),
        ResponseSpec::ok(running.to_vec()),
        ResponseSpec::ok(complete),
    ]);
    let downloader =
        Downloader::with_base_url("tests@example.com", &server.base_url, policy(2)).unwrap();

    let resolved = downloader.resolve(None).unwrap();
    assert_eq!(resolved.date, "20260801");
    assert!(resolved.url.contains("/zhwiki/20260801/"));

    let requests = server.finish();
    assert!(requests[1].contains("/zhwiki/20260901/dumpstatus.json"));
    assert!(requests[2].contains("/zhwiki/20260801/dumpstatus.json"));
}

#[test]
fn resumes_a_partial_download_with_a_validated_range() {
    let body = b"abcdef";
    let server = MockServer::start(vec![ResponseSpec {
        status: "206 Partial Content",
        headers: vec![("Content-Range", "bytes 3-5/6".to_owned())],
        body: b"def".to_vec(),
        declared_length: None,
    }]);
    let cache = TempDir::new().unwrap();
    let final_path = cache.path().join("dump.xml.bz2");
    std::fs::write(partial_path(&final_path), b"abc").unwrap();
    let downloader =
        Downloader::with_base_url("tests@example.com", &server.base_url, policy(2)).unwrap();

    let result = downloader
        .download(
            &dump(format!("{}dump.xml.bz2", server.base_url), body),
            cache.path(),
        )
        .unwrap();
    assert_eq!(std::fs::read(result).unwrap(), body);
    let requests = server.finish();
    assert!(requests[0].contains("range: bytes=3-") || requests[0].contains("Range: bytes=3-"));
}

#[test]
fn rejects_a_partial_response_for_the_wrong_range() {
    let body = b"abcdef";
    let server = MockServer::start(vec![ResponseSpec {
        status: "206 Partial Content",
        headers: vec![("Content-Range", "bytes 2-5/6".to_owned())],
        body: b"cdef".to_vec(),
        declared_length: None,
    }]);
    let cache = TempDir::new().unwrap();
    let final_path = cache.path().join("dump.xml.bz2");
    std::fs::write(partial_path(&final_path), b"abc").unwrap();
    let downloader =
        Downloader::with_base_url("tests@example.com", &server.base_url, policy(2)).unwrap();

    let error = downloader
        .download(
            &dump(format!("{}dump.xml.bz2", server.base_url), body),
            cache.path(),
        )
        .unwrap_err();
    assert!(matches!(
        error,
        DownloadError::InvalidContentRange {
            expected_start: 3,
            ..
        }
    ));
    assert_eq!(std::fs::read(partial_path(&final_path)).unwrap(), b"abc");
    assert!(!final_path.exists());
    server.finish();
}

#[test]
fn restarts_safely_when_a_server_ignores_the_range() {
    let body = b"abcdef";
    let server = MockServer::start(vec![ResponseSpec::ok(body.to_vec())]);
    let cache = TempDir::new().unwrap();
    let final_path = cache.path().join("dump.xml.bz2");
    std::fs::write(partial_path(&final_path), b"abc").unwrap();
    let downloader =
        Downloader::with_base_url("tests@example.com", &server.base_url, policy(2)).unwrap();

    let result = downloader
        .download(
            &dump(format!("{}dump.xml.bz2", server.base_url), body),
            cache.path(),
        )
        .unwrap();
    assert_eq!(std::fs::read(result).unwrap(), body);
    server.finish();
}

#[test]
fn honors_zero_retry_after_and_retries_transient_statuses() {
    let body = b"complete";
    let server = MockServer::start(vec![
        ResponseSpec {
            status: "429 Too Many Requests",
            headers: vec![("Retry-After", "0".to_owned())],
            body: Vec::new(),
            declared_length: None,
        },
        ResponseSpec {
            status: "503 Service Unavailable",
            headers: Vec::new(),
            body: Vec::new(),
            declared_length: None,
        },
        ResponseSpec::ok(body.to_vec()),
    ]);
    let cache = TempDir::new().unwrap();
    let downloader =
        Downloader::with_base_url("tests@example.com", &server.base_url, policy(4)).unwrap();

    downloader
        .download(
            &dump(format!("{}dump.xml.bz2", server.base_url), body),
            cache.path(),
        )
        .unwrap();
    assert_eq!(server.finish().len(), 3);
}

#[test]
fn retains_a_partial_file_after_repeated_truncated_bodies() {
    let expected = b"abcdef";
    let server = MockServer::start(vec![
        ResponseSpec {
            status: "200 OK",
            headers: Vec::new(),
            body: b"abc".to_vec(),
            declared_length: Some(6),
        },
        ResponseSpec {
            status: "206 Partial Content",
            headers: vec![("Content-Range", "bytes 3-5/6".to_owned())],
            body: b"d".to_vec(),
            declared_length: Some(3),
        },
    ]);
    let cache = TempDir::new().unwrap();
    let final_path = cache.path().join("dump.xml.bz2");
    let downloader =
        Downloader::with_base_url("tests@example.com", &server.base_url, policy(2)).unwrap();

    let error = downloader
        .download(
            &dump(format!("{}dump.xml.bz2", server.base_url), expected),
            cache.path(),
        )
        .unwrap_err();
    assert!(matches!(error, DownloadError::Io { .. }));
    assert!(!final_path.exists());
    assert!(partial_path(&final_path).exists());
    assert_eq!(server.finish().len(), 2);
}

#[test]
fn checksum_failure_never_creates_the_final_file() {
    let body = b"bad";
    let server = MockServer::start(vec![ResponseSpec::ok(body.to_vec())]);
    let cache = TempDir::new().unwrap();
    let final_path = cache.path().join("dump.xml.bz2");
    let downloader =
        Downloader::with_base_url("tests@example.com", &server.base_url, policy(2)).unwrap();
    let mut expected = dump(format!("{}dump.xml.bz2", server.base_url), body);
    expected.sha1 = digest(b"not bad");

    let error = downloader.download(&expected, cache.path()).unwrap_err();
    assert!(matches!(error, DownloadError::ChecksumMismatch { .. }));
    assert!(!final_path.exists());
    assert!(partial_path(&final_path).exists());
    server.finish();
}

#[test]
fn oversized_response_never_creates_the_final_file() {
    let body = b"abcdef";
    let server = MockServer::start(vec![ResponseSpec::ok(body.to_vec())]);
    let cache = TempDir::new().unwrap();
    let final_path = cache.path().join("dump.xml.bz2");
    let downloader =
        Downloader::with_base_url("tests@example.com", &server.base_url, policy(2)).unwrap();
    let mut expected = dump(format!("{}dump.xml.bz2", server.base_url), body);
    expected.size -= 1;

    let error = downloader.download(&expected, cache.path()).unwrap_err();
    assert!(matches!(error, DownloadError::SizeMismatch { .. }));
    assert!(!final_path.exists());
    assert_eq!(std::fs::read(partial_path(&final_path)).unwrap(), body);
    server.finish();
}

#[test]
fn reuses_an_already_valid_final_file_without_network_access() {
    let body = b"cached";
    let cache = TempDir::new().unwrap();
    let final_path = cache.path().join("dump.xml.bz2");
    std::fs::write(&final_path, body).unwrap();
    let downloader =
        Downloader::with_base_url("tests@example.com", "http://127.0.0.1:1/", policy(1)).unwrap();

    let result = downloader
        .download(
            &dump("http://127.0.0.1:1/dump.xml.bz2".to_owned(), body),
            cache.path(),
        )
        .unwrap();
    assert_eq!(result, final_path);
    assert!(manifest_path(&result).exists());
}
