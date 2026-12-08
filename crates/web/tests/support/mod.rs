//! A small HTTP server on localhost for the network bindings' tests: it
//! answers by path, honours `Range`, and records what it was asked.

#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ircord_web::{Config, Page};
use url::Url;

/// A request the server saw.
#[derive(Clone, Debug)]
pub struct Seen {
    pub method: String,
    pub path: String,
    /// Lower-case names.
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

pub struct Reply {
    pub path: String,
    pub status: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub delay: Duration,
    /// Answer `Range` requests with 206.
    pub ranges: bool,
    /// Send the head and this many body bytes, wait, then the rest.
    pub split: Option<(usize, Duration)>,
}

impl Reply {
    pub fn ok(path: &str, ty: &str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            path: path.into(),
            status: "200 OK".into(),
            headers: vec![("Content-Type".into(), ty.into())],
            body: body.into(),
            delay: Duration::ZERO,
            ranges: false,
            split: None,
        }
    }

    pub fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }

    pub fn after(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    /// The head and `first` bytes now, the rest after `wait`.
    pub fn split(mut self, first: usize, wait: Duration) -> Self {
        self.split = Some((first, wait));
        self
    }

    pub fn ranged(mut self) -> Self {
        self.ranges = true;
        self
    }
}

pub struct Server {
    pub base: Url,
    pub seen: Arc<Mutex<Vec<Seen>>>,
}

impl Server {
    pub fn url(&self, path: &str) -> Url {
        self.base.join(path).unwrap()
    }

    /// The origin, as a page's `Origin` header and CORS name it.
    pub fn origin(&self) -> String {
        self.base.origin().ascii_serialization()
    }

    pub fn requests(&self, path: &str) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.path == path)
            .cloned()
            .collect()
    }

    pub fn request(&self, path: &str) -> Seen {
        self.requests(path)
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("no request for {path}"))
    }
}

fn range(header: Option<&String>, len: usize) -> Option<(usize, usize)> {
    let spec = header?.strip_prefix("bytes=")?;
    let (a, b) = spec.split_once('-')?;
    let a: usize = a.trim().parse().ok()?;
    let b: usize = match b.trim() {
        "" => len.saturating_sub(1),
        b => b.parse::<usize>().ok()?.min(len.saturating_sub(1)),
    };
    (a <= b && a < len).then_some((a, b))
}

pub fn serve(replies: Vec<Reply>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let replies = Arc::new(replies);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let replies = replies.clone();
            let log = log.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let mut parts = line.split_whitespace();
                    let method = parts.next().unwrap_or("GET").to_string();
                    let path = parts.next().unwrap_or("/").to_string();
                    let mut headers = HashMap::new();
                    loop {
                        let mut h = String::new();
                        if reader.read_line(&mut h).is_err() || h.trim().is_empty() {
                            break;
                        }
                        if let Some((k, v)) = h.split_once(':') {
                            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                        }
                    }
                    let len: usize = headers
                        .get("content-length")
                        .and_then(|l| l.parse().ok())
                        .unwrap_or(0);
                    let mut body = vec![0; len];
                    if reader.read_exact(&mut body).is_err() {
                        return;
                    }
                    log.lock().unwrap().push(Seen {
                        method: method.clone(),
                        path: path.clone(),
                        headers: headers.clone(),
                        body: body.clone(),
                    });
                    let mut out = Vec::new();
                    match replies.iter().find(|r| r.path == path) {
                        Some(r) => {
                            std::thread::sleep(r.delay);
                            let (status, part, extra) = match range(
                                headers.get("range"),
                                r.body.len(),
                            )
                            .filter(|_| r.ranges)
                            {
                                Some((a, b)) => (
                                    "206 Partial Content".to_string(),
                                    &r.body[a..=b],
                                    Some(format!("bytes {a}-{b}/{}", r.body.len())),
                                ),
                                None => (r.status.clone(), &r.body[..], None),
                            };
                            let echo = r.path.starts_with("/echo");
                            let payload: Vec<u8> = if echo { body.clone() } else { part.to_vec() };
                            let _ = write!(out, "HTTP/1.1 {status}\r\n");
                            for (k, v) in &r.headers {
                                let _ = write!(out, "{k}: {v}\r\n");
                            }
                            if let Some(cr) = extra {
                                let _ = write!(out, "Content-Range: {cr}\r\n");
                            }
                            if r.ranges {
                                let _ = write!(out, "Accept-Ranges: bytes\r\n");
                            }
                            let _ = write!(out, "Content-Length: {}\r\n\r\n", payload.len());
                            out.extend_from_slice(&payload);
                        }
                        None => out.extend_from_slice(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
                        ),
                    }
                    let split = replies
                        .iter()
                        .find(|r| r.path == path)
                        .and_then(|r| r.split);
                    let wrote = match split {
                        Some((first, wait)) => {
                            let head = out
                                .windows(4)
                                .position(|w| w == b"\r\n\r\n")
                                .map_or(out.len(), |i| i + 4);
                            let at = (head + first).min(out.len());
                            let now = stream.write_all(&out[..at]).and_then(|_| stream.flush());
                            std::thread::sleep(wait);
                            now.and_then(|_| stream.write_all(&out[at..]))
                        }
                        None => stream.write_all(&out),
                    };
                    if wrote.is_err() {
                        return;
                    }
                }
            });
        }
    });
    Server { base, seen }
}

/// A page that may show any URL.
pub fn page() -> Page {
    page_with(Config::default())
}

pub fn page_with(config: Config) -> Page {
    Page::new(Config {
        allow: Box::new(|_| true),
        ..config
    })
    .expect("a page")
}

/// Load an empty document at `url` and run it until idle.
pub fn at(url: Url) -> Page {
    let mut p = page();
    p.load_html(url, "<!doctype html><title>t</title><body></body>");
    p.run_until_idle(Duration::from_secs(5));
    p
}

/// Run script, then the page until `done` (a script expression) is true or
/// the time is up; returns `probe`'s value.
pub fn settle(p: &mut Page, script: &str, done: &str, probe: &str) -> String {
    p.eval(script).unwrap_or_else(|e| panic!("{script}: {e}"));
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        p.run_until_idle(Duration::from_millis(50));
        if p.eval(done).as_deref() == Ok("true") {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    p.eval(probe).unwrap_or_else(|e| panic!("{probe}: {e}"))
}
