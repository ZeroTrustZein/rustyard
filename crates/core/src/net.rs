//! HTTPS-only networking. Redirects to plain HTTP are refused.
//!
//! Without the `net` feature (the Cloudflare Worker, which runs as
//! WebAssembly and fetches through the Workers runtime) every request fails
//! with an error instead.

#[cfg(feature = "net")]
use crate::Error;
use crate::{Result, bail};
#[cfg(feature = "net")]
use reqwest::StatusCode;
#[cfg(feature = "net")]
use reqwest::blocking::{Client, Response};
#[cfg(feature = "net")]
use reqwest::header::{CONTENT_RANGE, ETAG, IF_NONE_MATCH, RANGE};
use sha2::{Digest, Sha256};
use std::io::Read;
#[cfg(feature = "net")]
use std::io::{Seek, Write};
use std::path::Path;
#[cfg(feature = "net")]
use std::sync::OnceLock;
#[cfg(feature = "net")]
use std::time::Duration;

pub const USER_AGENT: &str = concat!("rustyard/", env!("CARGO_PKG_VERSION"));

#[cfg(feature = "net")]
pub fn client() -> Result<&'static Client> {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    if let Some(c) = CLIENT.get() {
        return Ok(c);
    }
    let c = Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        // For each wait, not for the whole download: first for the headers,
        // then for every read. A request can set its own total instead.
        .timeout(Duration::from_secs(30))
        .https_only(true)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.url().scheme() != "https" {
                attempt.error("refusing a redirect to a non-HTTPS URL")
            } else if attempt.previous().len() > 10 {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|e| {
            let cause = std::error::Error::source(&e).map(|s| format!(" ({s})")).unwrap_or_default();
            Error::network(format!(
                "cannot make secure connections{cause}. If this system has no trusted root certificates, install the ca-certificates package."
            ))
        })?;
    Ok(CLIENT.get_or_init(|| c))
}

#[cfg(feature = "net")]
fn check_https(url: &str) -> Result<()> {
    if !url.starts_with("https://") {
        bail!("refusing non-HTTPS URL {url}");
    }
    Ok(())
}

/// Checksum files and API replies are far smaller.
#[cfg(feature = "net")]
const MAX_TEXT: u64 = 32 * 1024 * 1024;
#[cfg(feature = "net")]
const MAX_IF_CHANGED: u64 = 64 * 1024 * 1024;

#[cfg(feature = "net")]
pub fn get_text(url: &str) -> Result<String> {
    check_https(url)?;
    text(get_with(client()?, url, Duration::from_secs(60), MAX_TEXT)?)
}

/// The whole body as text, or an error if it is too large.
#[cfg(feature = "net")]
pub(crate) fn read_text(resp: Response, url: &str) -> Result<String> {
    text(read_body(resp, url, MAX_TEXT)?)
}

#[cfg(feature = "net")]
fn text(bytes: Vec<u8>) -> Result<String> {
    String::from_utf8(bytes).map_err(|_| Error::new("stream did not contain valid UTF-8"))
}

#[cfg(feature = "net")]
pub fn get_bytes(url: &str, max: u64) -> Result<Vec<u8>> {
    check_https(url)?;
    get_with(client()?, url, Duration::from_secs(30), max)
}

#[cfg(feature = "net")]
fn get_with(client: &Client, url: &str, timeout: Duration, max: u64) -> Result<Vec<u8>> {
    let resp = client.get(url).timeout(timeout).send()?;
    if !resp.status().is_success() {
        bail!("{url}: HTTP {}", resp.status());
    }
    read_body(resp, url, max)
}

/// The whole body, or an error if it is larger than `max` bytes.
#[cfg(feature = "net")]
fn read_body(resp: Response, url: &str, max: u64) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    resp.take(max + 1)
        .read_to_end(&mut body)
        .map_err(|e| Error::network(e.to_string()))?;
    if body.len() as u64 > max {
        bail!("{url}: larger than {max} bytes");
    }
    Ok(body)
}

pub enum Fetched {
    NotModified,
    /// HTTP 404, so the caller can try somewhere else.
    NotFound,
    Body {
        bytes: Vec<u8>,
        etag: Option<String>,
    },
}

#[cfg(feature = "net")]
pub fn get_if_changed(url: &str, etag: Option<&str>) -> Result<Fetched> {
    check_https(url)?;
    get_if_changed_with(client()?, url, etag)
}

#[cfg(feature = "net")]
pub(crate) fn get_if_changed_with(client: &Client, url: &str, etag: Option<&str>) -> Result<Fetched> {
    get_if_changed_up_to(client, url, etag, MAX_IF_CHANGED)
}

#[cfg(feature = "net")]
fn get_if_changed_up_to(client: &Client, url: &str, etag: Option<&str>, max: u64) -> Result<Fetched> {
    let mut req = client.get(url).timeout(Duration::from_secs(60));
    if let Some(tag) = etag {
        req = req.header(IF_NONE_MATCH, tag);
    }
    let resp = req.send()?;
    match resp.status() {
        StatusCode::NOT_MODIFIED => return Ok(Fetched::NotModified),
        StatusCode::NOT_FOUND => return Ok(Fetched::NotFound),
        s if !s.is_success() => bail!("{url}: HTTP {s}"),
        _ => {}
    }
    let etag = resp
        .headers()
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let bytes = read_body(resp, url, max)?;
    Ok(Fetched::Body { bytes, etag })
}

/// Stream `url` into `dest`, hashing as it goes. Returns the SHA-256 hex.
/// `progress(done, total)` is called as data arrives (`total` 0 if unknown).
/// A dropped or stalled connection is retried, continuing where it stopped
/// if the server still has the same file.
#[cfg(feature = "net")]
pub fn download(url: &str, dest: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<String> {
    check_https(url)?;
    download_with(client()?, url, dest, Duration::from_secs(1), progress)
}

/// Attempts in a row that may fail without getting `PROGRESS` bytes further.
#[cfg(feature = "net")]
const ATTEMPTS: u32 = 4;
#[cfg(feature = "net")]
const PROGRESS: u64 = 1024 * 1024;

#[cfg(feature = "net")]
fn download_with(
    client: &Client,
    url: &str,
    dest: &Path,
    pause: Duration,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut part = Partial {
        file: std::fs::File::create(dest)?,
        hasher: Sha256::new(),
        done: 0,
        total: None,
        etag: None,
    };
    let (mut failures, mut furthest) = (0, 0);
    loop {
        match part.fetch(client, url, progress) {
            Ok(()) => break,
            Err(Failure::Final(e)) => return Err(e),
            Err(Failure::Retry(e)) => {
                if part.done >= furthest + PROGRESS {
                    (failures, furthest) = (0, part.done);
                }
                failures += 1;
                if failures == ATTEMPTS {
                    return Err(e);
                }
                std::thread::sleep(pause * 2u32.pow(failures - 1));
            }
        }
    }
    part.file.sync_all()?;
    Ok(hex(&part.hasher.finalize()))
}

#[cfg(feature = "net")]
enum Failure {
    Retry(Error),
    Final(Error),
}

/// A download so far: `file` and `hasher` have both seen `done` bytes.
#[cfg(feature = "net")]
struct Partial {
    file: std::fs::File,
    hasher: Sha256,
    done: u64,
    total: Option<u64>,
    etag: Option<String>,
}

#[cfg(feature = "net")]
impl Partial {
    fn restart(&mut self) -> std::io::Result<()> {
        self.file.set_len(0)?;
        self.file.rewind()?;
        self.hasher = Sha256::new();
        self.done = 0;
        Ok(())
    }

    /// One request, for the part that is still missing.
    fn fetch(
        &mut self,
        client: &Client,
        url: &str,
        progress: &mut dyn FnMut(u64, u64),
    ) -> std::result::Result<(), Failure> {
        let local = |e: std::io::Error| Failure::Final(e.into());
        // Without an ETag there is no telling whether it is still the same file.
        let resume = self.done > 0 && self.etag.is_some();
        let mut req = client.get(url);
        if resume {
            req = req.header(RANGE, format!("bytes={}-", self.done));
        }
        let mut resp = req.send().map_err(|e| {
            if e.is_redirect() || e.is_builder() {
                Failure::Final(e.into())
            } else {
                Failure::Retry(e.into())
            }
        })?;
        let status = resp.status();
        let header = |name| {
            let value = resp.headers().get(name)?;
            value.to_str().ok().map(str::to_string)
        };
        let etag = header(ETAG);
        if resume && (status == StatusCode::PARTIAL_CONTENT || status == StatusCode::RANGE_NOT_SATISFIABLE) {
            let rest = self
                .total
                .map(|t| format!("bytes {}-{}/{t}", self.done, t.saturating_sub(1)));
            if status != StatusCode::PARTIAL_CONTENT || etag != self.etag || header(CONTENT_RANGE) != rest {
                self.restart().map_err(local)?;
                return Err(Failure::Retry(Error::new("the file changed during the download")));
            }
        } else if status.is_success() {
            self.restart().map_err(local)?;
            self.total = resp.content_length();
            // Only a strong ETag promises identical bytes.
            self.etag = etag.filter(|t| self.total.is_some() && !t.starts_with("W/"));
        } else {
            let e = Error::new(format!("download failed: HTTP {status} for {url}"));
            let passing = status.is_server_error()
                || status == StatusCode::TOO_MANY_REQUESTS
                || status == StatusCode::REQUEST_TIMEOUT;
            return Err(if passing { Failure::Retry(e) } else { Failure::Final(e) });
        }
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = resp
                .read(&mut buf)
                .map_err(|e| Failure::Retry(Error::network(format!("download interrupted: {e}"))))?;
            if n == 0 {
                break;
            }
            self.file.write_all(&buf[..n]).map_err(local)?;
            self.hasher.update(&buf[..n]);
            self.done += n as u64;
            progress(self.done, self.total.unwrap_or(0));
        }
        if let Some(total) = self.total.filter(|&t| t != self.done) {
            return Err(Failure::Retry(Error::network(format!(
                "download incomplete: got {} of {total} bytes",
                self.done
            ))));
        }
        Ok(())
    }
}

#[cfg(not(feature = "net"))]
pub fn get_text(url: &str) -> Result<String> {
    bail!("{url}: this build of Rustyard has no network access")
}

#[cfg(not(feature = "net"))]
pub fn get_bytes(url: &str, _max: u64) -> Result<Vec<u8>> {
    get_text(url).map(String::into_bytes)
}

#[cfg(not(feature = "net"))]
pub fn get_if_changed(url: &str, _etag: Option<&str>) -> Result<Fetched> {
    get_text(url).map(|_| Fetched::NotModified)
}

#[cfg(not(feature = "net"))]
pub fn download(url: &str, _dest: &Path, _progress: &mut dyn FnMut(u64, u64)) -> Result<String> {
    get_text(url)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

#[cfg(feature = "net")]
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    pub(crate) type Reply = Box<dyn Fn(&mut TcpStream) + Send>;

    /// A server that hands each connection, in order, to the next of `replies`
    /// together with the request it got. Returns its URL and the thread,
    /// which yields the requests.
    pub(crate) fn serve(replies: Vec<Reply>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for reply in replies {
                let (mut s, _) = listener.accept().unwrap();
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.ends_with(b"\r\n\r\n") && s.read(&mut byte).unwrap() == 1 {
                    head.push(byte[0]);
                }
                requests.push(String::from_utf8(head).unwrap().to_lowercase());
                reply(&mut s);
            }
            requests
        });
        (url, thread)
    }

    pub(crate) fn reply(text: &'static str) -> Reply {
        Box::new(move |s| s.write_all(text.as_bytes()).unwrap())
    }

    /// Plain HTTP and no proxy, for the local test server. Waits long: a client
    /// that gives up on a busy computer asks again, and gets the next reply.
    pub(crate) fn test_client() -> Client {
        client_that_waits(Duration::from_secs(30))
    }

    fn client_that_waits(timeout: Duration) -> Client {
        Client::builder().no_proxy().timeout(timeout).build().unwrap()
    }

    /// [`download`] from the local test server.
    pub(crate) fn download_here(url: &str, dest: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<String> {
        download_with(&test_client(), url, dest, Duration::ZERO, progress)
    }

    fn fetch(url: &str) -> (Result<String>, Vec<u8>) {
        fetch_with(&test_client(), url)
    }

    fn fetch_with(client: &Client, url: &str) -> (Result<String>, Vec<u8>) {
        let dir = crate::archive::tests::temp_dir("net");
        let dest = dir.join("file");
        let r = download_with(client, url, &dest, Duration::ZERO, &mut |_, _| {});
        let bytes = std::fs::read(&dest).unwrap();
        std::fs::remove_dir_all(dir).ok();
        (r, bytes)
    }

    const CUT: &str = "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nETag: \"a\"\r\n\r\n0123";

    #[test]
    fn only_https_urls_are_fetched() {
        for url in ["http://example.invalid/", "ftp://example.invalid/", "example.invalid"] {
            assert!(check_https(url).is_err(), "{url}");
        }
        assert!(check_https("https://example.invalid/").is_ok());
    }

    #[test]
    fn resumes_after_a_dropped_connection() {
        let (url, server) = serve(vec![
            reply(CUT),
            reply(
                "HTTP/1.1 206 Partial Content\r\nContent-Length: 6\r\nETag: \"a\"\r\nContent-Range: bytes 4-9/10\r\n\r\n456789",
            ),
        ]);
        let (r, bytes) = fetch(&url);
        assert_eq!(bytes, b"0123456789");
        assert_eq!(r.unwrap(), hex(&Sha256::digest(b"0123456789")));
        let requests = server.join().unwrap();
        assert!(!requests[0].contains("range:"));
        assert!(requests[1].contains("range: bytes=4-\r\n"), "{}", requests[1]);
    }

    #[test]
    fn starts_over_when_the_file_changed() {
        let whole = "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nETag: \"b\"\r\n\r\nnew";
        for second in [
            "HTTP/1.1 206 Partial Content\r\nContent-Length: 6\r\nETag: \"b\"\r\nContent-Range: bytes 4-9/10\r\n\r\n456789",
            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\n\r\n",
        ] {
            let (url, server) = serve(vec![reply(CUT), reply(second), reply(whole)]);
            let (r, bytes) = fetch(&url);
            assert_eq!(bytes, b"new");
            assert_eq!(r.unwrap(), hex(&Sha256::digest(b"new")));
            assert!(!server.join().unwrap()[2].contains("range:"));
        }
        // A server that ignores the range sends everything again.
        let (url, server) = serve(vec![reply(CUT), reply(whole)]);
        assert_eq!(fetch(&url).1, b"new");
        server.join().unwrap();
    }

    #[test]
    fn a_stall_fails_but_a_slow_download_does_not() {
        let ended = Arc::new(AtomicBool::new(false));
        let ending = ended.clone();
        let mut replies: Vec<Reply> = vec![Box::new(move |s| {
            s.write_all(CUT.as_bytes()).unwrap();
            // Open and silent for far longer than the client waits.
            let (open, ending) = (s.try_clone().unwrap(), ending.clone());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(20));
                ending.store(true, Ordering::SeqCst);
                drop(open);
            });
        })];
        // Takes longer in all than the client waits for one read. Every further
        // attempt gets it, so that a busy computer may lose one.
        replies.extend((1..ATTEMPTS).map(|_| -> Reply {
            Box::new(|s| {
                // In its own thread, so that a lost attempt does not keep the
                // next one waiting.
                let mut s = s.try_clone().unwrap();
                std::thread::spawn(move || {
                    let mut sent = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 25\r\n\r\n");
                    for _ in 0..25 {
                        std::thread::sleep(Duration::from_millis(100));
                        sent = sent.and_then(|()| s.write_all(b"x"));
                    }
                });
            })
        }));
        // Not joined, as it goes on waiting for the attempts nobody makes.
        let (url, _server) = serve(replies);
        let (r, bytes) = fetch_with(&client_that_waits(Duration::from_secs(2)), &url);
        r.unwrap();
        assert_eq!(bytes, [b'x'; 25]);
        assert!(!ended.load(Ordering::SeqCst), "the stall ended by itself");
    }

    #[test]
    fn conditional_get() {
        let (url, server) = serve(vec![
            reply("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nETag: \"e1\"\r\nConnection: close\r\n\r\n{}"),
            reply("HTTP/1.1 304 Not Modified\r\nETag: \"e1\"\r\nConnection: close\r\n\r\n"),
            reply("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        ]);
        let client = test_client();
        let Fetched::Body { bytes, etag } = get_if_changed_with(&client, &url, None).unwrap() else {
            panic!("expected a body");
        };
        assert_eq!((bytes.as_slice(), etag.as_deref()), (&b"{}"[..], Some("\"e1\"")));
        let r = get_if_changed_with(&client, &url, Some("\"e1\"")).unwrap();
        assert!(matches!(r, Fetched::NotModified));
        let r = get_if_changed_with(&client, &url, None).unwrap();
        assert!(matches!(r, Fetched::NotFound));
        let requests = server.join().unwrap();
        assert!(!requests[0].contains("if-none-match"));
        assert!(requests[1].contains("if-none-match: \"e1\"\r\n"), "{}", requests[1]);
    }

    #[test]
    fn a_body_over_the_limit_is_an_error_not_cut_short() {
        const FIVE: &str = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\n12345";
        let client = test_client();
        let (url, server) = serve((0..4).map(|_| reply(FIVE)).collect());
        let wait = Duration::from_secs(30);
        assert_eq!(get_with(&client, &url, wait, 5).unwrap(), b"12345");
        let too_large = format!("{url}: larger than 4 bytes");
        let e = get_with(&client, &url, wait, 4).unwrap_err();
        assert!(e.0 == too_large && !e.is_network(), "{e:?}");
        let whole = get_if_changed_up_to(&client, &url, None, 5).unwrap();
        assert!(matches!(whole, Fetched::Body { bytes, .. } if bytes == b"12345"));
        let e = get_if_changed_up_to(&client, &url, None, 4).err().unwrap();
        assert_eq!(e.0, too_large);
        server.join().unwrap();
    }

    #[test]
    fn only_a_missing_answer_is_a_network_error() {
        let client = test_client();
        let wait = Duration::from_secs(30);
        let (url, server) = serve(vec![
            reply("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            reply("HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            reply(CUT),
        ]);
        for status in ["404", "503"] {
            let e = get_with(&client, &url, wait, 100).unwrap_err();
            assert!(e.0.contains(status) && !e.is_network(), "{e:?}");
        }
        let e = get_with(&client, &url, wait, 100).unwrap_err();
        assert!(e.is_network(), "cut off halfway: {e:?}");
        server.join().unwrap();
        let e = get_with(&client, &url, wait, 100).unwrap_err();
        assert!(
            e.is_network() && e.to_string().starts_with("network error: "),
            "nobody listens any more: {e:?}"
        );
    }

    #[test]
    fn gives_up() {
        let missing = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n";
        let (url, server) = serve(vec![reply(missing)]);
        assert!(fetch(&url).0.unwrap_err().to_string().contains("404"));
        server.join().unwrap();

        let busy = "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let (url, server) = serve((0..ATTEMPTS).map(|_| reply(busy)).collect());
        assert!(fetch(&url).0.unwrap_err().to_string().contains("503"));
        server.join().unwrap();
    }
}
