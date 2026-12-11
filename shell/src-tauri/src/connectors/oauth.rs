//! OAuth for a desktop app, as Google's native-app page asks (decision 0017 section 4): PKCE with S256 and
//! a one-shot loopback listener on 127.0.0.1 (RFC 8252). The system browser does the sign-in, never a web view.

use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

/// How long a connection may take to send its request line. An idle one (a browser's preconnect, or any
/// local process) is dropped and cannot stall the real redirect.
const REQUEST_WINDOW: Duration = Duration::from_secs(2);
/// A sign-in that nobody finishes closes the listener after this long.
pub const SIGN_IN_DEADLINE: Duration = Duration::from_secs(5 * 60);

/// `n` random bytes from the OS.
pub fn random_bytes(n: usize) -> std::io::Result<Vec<u8>> {
    let mut b = vec![0u8; n];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b))?;
    Ok(b)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Base64url without padding (RFC 4648 section 5). Small enough to write here, so no dependency.
pub fn base64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |acc, (i, b)| acc | (u32::from(*b) << (16 - 8 * i)));
        let chars = chunk.len() + 1;
        for i in 0..chars {
            out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

/// The S256 challenge for a verifier.
pub fn challenge(verifier: &str) -> String {
    base64url(&Sha256::digest(verifier.as_bytes()))
}

/// A fresh verifier (32 random bytes), its challenge, and a `state` (16 random bytes, hex).
pub fn pkce() -> std::io::Result<(String, String, String)> {
    let verifier = base64url(&random_bytes(32)?);
    let state = hex(&random_bytes(16)?);
    Ok((challenge(&verifier), verifier, state))
}

/// What the redirect said.
#[derive(Debug, PartialEq, Eq)]
pub enum Redirect {
    Code(String),
    /// The user pressed Cancel at the provider.
    Cancelled,
}

#[derive(Debug, PartialEq, Eq)]
pub enum WaitError {
    Timeout,
    Failed,
}

pub struct Listener {
    inner: TcpListener,
}

/// Binds 127.0.0.1 on a random free port. Never 0.0.0.0, never `localhost`.
pub fn bind() -> std::io::Result<Listener> {
    let inner = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
    inner.set_nonblocking(true)?;
    Ok(Listener { inner })
}

fn reply(stream: &mut TcpStream, status: &str, text: &str) {
    let _ = stream.set_write_timeout(Some(REQUEST_WINDOW));
    let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
}

fn headers_end(buf: &[u8]) -> bool {
    buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.windows(2).any(|w| w == b"\n\n")
}

/// The request line of one connection, within the window. None for an idle or broken one.
fn request_line(stream: &mut TcpStream) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    let start = Instant::now();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 512];
    // Read through the end of the headers, so closing the socket never leaves unread bytes (macOS then sends a reset).
    while buf.len() < 16384 && !headers_end(&buf) {
        let left = REQUEST_WINDOW.checked_sub(start.elapsed())?;
        stream.set_read_timeout(Some(left.max(Duration::from_millis(1)))).ok()?;
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    if !buf.contains(&b'\n') {
        return None;
    }
    let line = buf.split(|b| *b == b'\n').next()?;
    String::from_utf8(line.to_vec()).ok().map(|l| l.trim_end().to_string())
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl Listener {
    pub fn port(&self) -> u16 {
        self.inner.local_addr().map(|a| a.port()).unwrap_or(0)
    }

    pub fn addr(&self) -> Option<SocketAddr> {
        self.inner.local_addr().ok()
    }

    /// Waits for the one redirect that carries `state`. A request with another or no `state` gets a plain reply
    /// and does not use up the accept. Consumes the listener: it closes when this returns.
    pub fn wait(self, state: &str, deadline: Duration) -> Result<Redirect, WaitError> {
        let end = Instant::now() + deadline;
        loop {
            let left = end.checked_duration_since(Instant::now()).ok_or(WaitError::Timeout)?;
            let mut fd = libc::pollfd { fd: self.inner.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            let ms = left.as_millis().min(i32::MAX as u128) as i32;
            // SAFETY: one valid pollfd, and the count says so.
            let ready = unsafe { libc::poll(&mut fd, 1, ms.max(1)) };
            if ready < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(WaitError::Failed);
            }
            if ready == 0 {
                continue;
            }
            let mut stream = match self.inner.accept() {
                Ok((s, _)) => s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                Err(_) => continue,
            };
            let Some(line) = request_line(&mut stream) else { continue };
            let mut parts = line.split_whitespace();
            let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            let url = url::Url::parse(&format!("http://127.0.0.1{target}")).ok().filter(|_| method == "GET" && target.starts_with('/'));
            let Some(url) = url else {
                reply(&mut stream, "400 Bad Request", "Not a sign-in redirect.");
                continue;
            };
            let query: Vec<(String, String)> = url.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
            let get = |k: &str| query.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
            if !get("state").is_some_and(|s| same(s, state)) {
                reply(&mut stream, "400 Bad Request", "Not the sign-in this app started.");
                continue;
            }
            if get("error").is_some() {
                reply(&mut stream, "200 OK", "Sign-in cancelled. You can close this tab.");
                return Ok(Redirect::Cancelled);
            }
            match get("code").filter(|c| !c.is_empty()) {
                Some(code) => {
                    reply(&mut stream, "200 OK", "Signed in. You can close this tab and go back to Companion.");
                    return Ok(Redirect::Code(code.to_string()));
                }
                None => reply(&mut stream, "400 Bad Request", "No sign-in code."),
            }
        }
    }
}
