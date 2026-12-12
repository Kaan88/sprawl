//! A small blocking HTTP POST over WinHTTP: Windows' own TLS and certificate store, and the
//! system proxy settings. Declared by hand (no `windows-sys` features: the build's command line
//! is already at its limit).

use std::time::Duration;

/// An HTTP answer: status code, `Retry-After` in seconds if given, and the body.
#[derive(Debug)]
pub struct Response {
    pub status: u32,
    pub retry_after: Option<u64>,
    pub body: String,
}

/// Split `http[s]://host[:port]/path` into (secure, host, port, path).
pub(crate) fn split_url(url: &str) -> Result<(bool, String, u16, String), String> {
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) || url.contains(['\\', '#']) {
        return Err("the address contains whitespace, a backslash or a fragment".into());
    }
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("not an http(s) address: {url}"));
    };
    let (authority, suffix) = match rest.find(['/', '?']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let default = if secure { 443 } else { 80 };
    let port = |s: &str| -> Result<u16, String> {
        if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) { return Err("bad port".into()); }
        s.parse::<u16>().ok().filter(|&p| p != 0).ok_or_else(|| "bad port".into())
    };
    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let (host, rest) = bracketed.split_once(']').ok_or("unclosed IPv6 address")?;
        host.parse::<std::net::Ipv6Addr>().map_err(|_| "invalid IPv6 address")?;
        let port = if rest.is_empty() { default } else { port(rest.strip_prefix(':').ok_or("text after IPv6 host")?)? };
        (host, port)
    } else {
        let (host, port) = match authority.split_once(':') {
            Some((host, p)) => (host, port(p)?),
            None => (authority, default),
        };
        let domain = host.strip_suffix('.').unwrap_or(host);
        if domain.is_empty() || host.len() > 253 || !domain.split('.').all(|label| !label.is_empty() && label.len() <= 63
            && !label.starts_with('-') && !label.ends_with('-') && label.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')) {
            return Err("invalid host".into());
        }
        if domain.bytes().all(|c| c.is_ascii_digit() || c == b'.') && domain.parse::<std::net::Ipv4Addr>().is_err() { return Err("invalid IPv4 address".into()); }
        (host, port)
    };
    let path = if suffix.starts_with('/') { suffix.to_string() } else { format!("/{suffix}") };
    Ok((secure, host.to_string(), port, path))
}

#[cfg(windows)]
mod ffi {
    use std::ffi::c_void;

    pub type H = *mut c_void;

    #[link(name = "winhttp")]
    extern "system" {
        pub fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> H;
        pub fn WinHttpSetTimeouts(h: H, resolve: i32, connect: i32, send: i32, receive: i32) -> i32;
        pub fn WinHttpConnect(h: H, server: *const u16, port: u16, reserved: u32) -> H;
        pub fn WinHttpOpenRequest(h: H, verb: *const u16, object: *const u16, version: *const u16, referrer: *const u16, accept: *const *const u16, flags: u32) -> H;
        pub fn WinHttpAddRequestHeaders(h: H, headers: *const u16, len: u32, modifiers: u32) -> i32;
        pub fn WinHttpSendRequest(h: H, headers: *const u16, hlen: u32, optional: *const c_void, olen: u32, total: u32, ctx: usize) -> i32;
        pub fn WinHttpReceiveResponse(h: H, reserved: *mut c_void) -> i32;
        pub fn WinHttpQueryHeaders(h: H, info: u32, name: *const u16, buf: *mut c_void, len: *mut u32, index: *mut u32) -> i32;
        pub fn WinHttpQueryDataAvailable(h: H, avail: *mut u32) -> i32;
        pub fn WinHttpReadData(h: H, buf: *mut c_void, len: u32, read: *mut u32) -> i32;
        pub fn WinHttpCloseHandle(h: H) -> i32;
        pub fn WinHttpSetOption(h: H, option: u32, buf: *const c_void, len: u32) -> i32;
    }

    pub const OPTION_REDIRECT_POLICY: u32 = 88;
    pub const REDIRECT_POLICY_NEVER: u32 = 0;

    pub const ACCESS_AUTOMATIC_PROXY: u32 = 4;
    pub const ACCESS_DEFAULT_PROXY: u32 = 0;
    pub const FLAG_SECURE: u32 = 0x0080_0000;
    pub const ADDREQ_ADD_REPLACE: u32 = 0x2000_0000 | 0x8000_0000;
    pub const QUERY_STATUS_CODE: u32 = 19;
    pub const QUERY_CUSTOM: u32 = 65535;
    pub const QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

    /// Closes the handle when dropped.
    pub struct Handle(pub H);

    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn last_error(what: &str) -> String {
    let e = std::io::Error::last_os_error();
    let code = e.raw_os_error().unwrap_or(0);
    let why = match code {
        12002 => "timed out".to_string(),
        12007 => "the server name couldn't be resolved".to_string(),
        12029 => "couldn't connect".to_string(),
        12030 => "the connection was dropped".to_string(),
        12175 => "a TLS or certificate error".to_string(),
        _ => format!("error {code}"),
    };
    format!("{what}: {why}")
}

/// An answer as bytes, with its `Location` header (for a redirect).
struct Raw {
    status: u32,
    retry_after: Option<u64>,
    location: Option<String>,
    body: Vec<u8>,
}

/// Whether `host` is allowed by `hosts`: an exact name, or `.example.com` for any host under it.
fn host_allowed(host: &str, hosts: &[&str]) -> bool {
    let host = host.to_ascii_lowercase();
    hosts.iter().any(|h| {
        let h = h.to_ascii_lowercase();
        if h.starts_with('.') { host.ends_with(&h) && host.len() > h.len() } else { host == h }
    })
}

/// GET `url` as bytes (up to `max` bytes), following redirects (at most 5) only over HTTPS and
/// only to a host in `hosts` (exact names, or `.example.com` for any host under it). For
/// downloads, such as Sprawl's own updates.
pub fn download(url: &str, hosts: &[&str], headers: &[(&str, String)], max: usize, timeout: Duration) -> Result<Vec<u8>, String> {
    download_checked(url, hosts, headers, max, timeout, &mut || Ok(()))
}

/// A caller's policy can veto each request, including a redirect after a request already sent.
pub fn download_checked(url: &str, hosts: &[&str], headers: &[(&str, String)], max: usize, timeout: Duration, permit: &mut dyn FnMut() -> Result<(), String>) -> Result<Vec<u8>, String> {
    download_requests(url, hosts, permit, |url| request_raw("GET", url, headers, None, timeout, None, max))
}

fn download_requests(url: &str, hosts: &[&str], permit: &mut dyn FnMut() -> Result<(), String>, mut request: impl FnMut(&str) -> Result<Raw, String>) -> Result<Vec<u8>, String> {
    let mut url = url.to_string();
    for _ in 0..6 {
        let (secure, host, _, _) = split_url(&url)?;
        if !secure || !host_allowed(&host, hosts) {
            return Err(format!("refused to download from {host}"));
        }
        permit()?;
        let r = request(&url)?;
        match r.status {
            200..=299 => return Ok(r.body),
            301 | 302 | 303 | 307 | 308 => url = r.location.ok_or("a redirect without an address")?,
            s => return Err(format!("the server answered {s}")),
        }
    }
    Err("too many redirects".into())
}

#[test]
fn download_checks_policy_again_before_following_a_redirect() {
    let offline = std::cell::Cell::new(false);
    let requests = std::cell::Cell::new(0);
    let result = download_requests("https://github.com/release", &["github.com"], &mut || {
        if offline.get() { Err("Working offline".into()) } else { Ok(()) }
    }, |_| {
        requests.set(requests.get() + 1);
        offline.set(true);
        Ok(Raw { status: 302, retry_after: None, location: Some("https://github.com/asset".into()), body: Vec::new() })
    });
    assert_eq!(result, Err("Working offline".into()));
    assert_eq!(requests.get(), 1);
}

/// POST `body` (JSON) to `url` with `headers`.
pub fn post(url: &str, headers: &[(&str, String)], body: &[u8], timeout: Duration) -> Result<Response, String> {
    request("POST", url, headers, Some(body), timeout, None)
}

/// POST, handing each piece of a successful answer to `chunk` as it arrives (an answer that
/// isn't 2xx is collected into `Response::body` as usual).
pub fn post_stream(url: &str, headers: &[(&str, String)], body: &[u8], timeout: Duration, chunk: &mut dyn FnMut(&[u8])) -> Result<Response, String> {
    request("POST", url, headers, Some(body), timeout, Some(chunk))
}

/// GET `url`.
pub fn get(url: &str, headers: &[(&str, String)], timeout: Duration) -> Result<Response, String> {
    request("GET", url, headers, None, timeout, None)
}

/// Splits a server-sent event stream into its `data:` payloads.
#[derive(Default)]
pub(crate) struct Sse {
    buf: Vec<u8>,
}

impl Sse {
    /// Feed bytes; returns the complete `data:` lines so far.
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=i).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']);
            if let Some(d) = line.strip_prefix("data:") {
                out.push(d.trim_start().to_string());
            }
        }
        out
    }
}

fn request(verb: &str, url: &str, headers: &[(&str, String)], body: Option<&[u8]>, timeout: Duration, chunk: Option<&mut dyn FnMut(&[u8])>) -> Result<Response, String> {
    let r = request_raw(verb, url, headers, body, timeout, chunk, 64 << 20)?;
    Ok(Response { status: r.status, retry_after: r.retry_after, body: String::from_utf8_lossy(&r.body).into_owned() })
}

#[cfg(windows)]
fn request_raw(verb: &str, url: &str, headers: &[(&str, String)], body: Option<&[u8]>, timeout: Duration, mut chunk: Option<&mut dyn FnMut(&[u8])>, max: usize) -> Result<Raw, String> {
    use ffi::*;
    use std::ptr::null;

    // Every request, including a direct GET, honors Work offline and the active AI Stop flag.
    super::request_gate()?;

    let (secure, host, port, path) = split_url(url)?;
    let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
    unsafe {
        let agent = wide("Sprawl");
        let mut session = Handle(WinHttpOpen(agent.as_ptr(), ACCESS_AUTOMATIC_PROXY, null(), null(), 0));
        if session.0.is_null() {
            // before Windows 8.1 there is no automatic proxy mode
            session = Handle(WinHttpOpen(agent.as_ptr(), ACCESS_DEFAULT_PROXY, null(), null(), 0));
        }
        if session.0.is_null() {
            return Err(last_error("WinHTTP"));
        }
        WinHttpSetTimeouts(session.0, 20_000, 20_000, ms, ms);
        // never follow a redirect: the key would go wherever it points
        let never = REDIRECT_POLICY_NEVER;
        if WinHttpSetOption(session.0, OPTION_REDIRECT_POLICY, (&never as *const u32).cast(), 4) == 0 {
            return Err(last_error("turning off redirects"));
        }
        let host_w = wide(&host);
        let connect = Handle(WinHttpConnect(session.0, host_w.as_ptr(), port, 0));
        if connect.0.is_null() {
            return Err(last_error(&format!("connecting to {host}")));
        }
        let verb = wide(verb);
        let path_w = wide(&path);
        let request = Handle(WinHttpOpenRequest(connect.0, verb.as_ptr(), path_w.as_ptr(), null(), null(), null(), if secure { FLAG_SECURE } else { 0 }));
        if request.0.is_null() {
            return Err(last_error("opening the request"));
        }
        let mut all = String::from(if body.is_some() { "Content-Type: application/json\r\n" } else { "" });
        for (k, v) in headers {
            // a header value can't break into another header
            all.push_str(&format!("{k}: {}\r\n", v.replace(['\r', '\n'], "")));
        }
        if !all.is_empty() {
            let hw = wide(&all);
            if WinHttpAddRequestHeaders(request.0, hw.as_ptr(), u32::MAX, ADDREQ_ADD_REPLACE) == 0 {
                return Err(last_error("adding headers"));
            }
        }
        let body = body.unwrap_or(&[]);
        let len = u32::try_from(body.len()).map_err(|_| "request too big".to_string())?;
        super::request_gate()?;
        if WinHttpSendRequest(request.0, null(), 0, body.as_ptr().cast(), len, len, 0) == 0 {
            return Err(last_error(&format!("sending to {host}")));
        }
        if WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0 {
            return Err(last_error(&format!("waiting for {host}")));
        }
        let number = |what: u32| -> Option<u32> {
            let mut v = 0u32;
            let mut size = 4u32;
            (WinHttpQueryHeaders(request.0, what | QUERY_FLAG_NUMBER, null(), (&mut v as *mut u32).cast(), &mut size, std::ptr::null_mut()) != 0).then_some(v)
        };
        let status = number(QUERY_STATUS_CODE).ok_or_else(|| last_error("reading the status"))?;
        // Retry-After as text, by name: seconds (an HTTP date is ignored)
        let retry_after = {
            let name = wide("Retry-After");
            let mut buf = [0u16; 64];
            let mut size = (buf.len() * 2) as u32;
            (WinHttpQueryHeaders(request.0, QUERY_CUSTOM, name.as_ptr(), buf.as_mut_ptr().cast(), &mut size, std::ptr::null_mut()) != 0)
                .then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).min(buf.len())]))
                .and_then(|s| s.trim().parse::<u64>().ok())
        };
        // Location: asked again with the size WinHTTP says it needs, if 2048 characters is short
        let location = {
            let name = wide("Location");
            let mut buf = vec![0u16; 2048];
            let mut size = (buf.len() * 2) as u32;
            let mut ok = WinHttpQueryHeaders(request.0, QUERY_CUSTOM, name.as_ptr(), buf.as_mut_ptr().cast(), &mut size, std::ptr::null_mut()) != 0;
            if !ok && (size as usize) > buf.len() * 2 && (size as usize) < 64 << 10 {
                buf = vec![0u16; size as usize / 2 + 1];
                size = (buf.len() * 2) as u32;
                ok = WinHttpQueryHeaders(request.0, QUERY_CUSTOM, name.as_ptr(), buf.as_mut_ptr().cast(), &mut size, std::ptr::null_mut()) != 0;
            }
            ok.then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).min(buf.len())]).trim().to_string())
        };
        // only a good answer streams; an error body is read whole, to be shown
        if !(200..300).contains(&status) {
            chunk = None;
        }
        let mut out = Vec::new();
        let mut streamed = 0usize;
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(request.0, &mut avail) == 0 {
                return Err(last_error("reading the answer"));
            }
            if avail == 0 {
                break;
            }
            // refuse anything over the limit
            if out.len() + streamed + avail as usize > max {
                return Err(format!("the answer is over {} MB", max >> 20));
            }
            let start = out.len();
            out.resize(start + avail as usize, 0);
            let mut read = 0u32;
            if WinHttpReadData(request.0, out[start..].as_mut_ptr().cast(), avail, &mut read) == 0 {
                return Err(last_error("reading the answer"));
            }
            out.truncate(start + read as usize);
            if let Some(c) = chunk.as_mut() {
                c(&out[start..]);
                streamed += out.len() - start;
                out.truncate(start);
            }
            if read == 0 {
                break;
            }
        }
        Ok(Raw { status, retry_after, location, body: out })
    }
}

#[cfg(not(windows))]
fn request_raw(_: &str, _: &str, _: &[(&str, String)], _: Option<&[u8]>, _: Duration, _: Option<&mut dyn FnMut(&[u8])>, _: usize) -> Result<Raw, String> {
    Err("HTTP is only built for Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};

    /// The tests that make requests, one at a time: one of them turns "Work offline" on.
    static NET: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// While working offline nothing goes out: the local server never sees a connection.
    #[test]
    fn offline_sends_nothing() {
        let _one = NET.lock().unwrap_or_else(|e| e.into_inner());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        crate::OFFLINE.store(true, std::sync::atomic::Ordering::Relaxed);
        let p = post(&format!("http://127.0.0.1:{port}/v1/x"), &[], b"{}", Duration::from_secs(5));
        let g = get(&format!("http://127.0.0.1:{port}/"), &[], Duration::from_secs(5));
        let d = download(&format!("https://127.0.0.1:{port}/"), &["127.0.0.1"], &[], 100, Duration::from_secs(5));
        let mut looked_up = false;
        let lookup = super::super::tools::web_search_with("Example app cache", |_| {
            looked_up = true;
            Err("unexpected lookup".into())
        });
        crate::OFFLINE.store(false, std::sync::atomic::Ordering::Relaxed);
        for r in [p.err(), g.err(), d.err(), lookup.err()] {
            assert_eq!(r.as_deref(), Some(crate::OFFLINE_MSG));
        }
        assert!(!looked_up, "Work offline must refuse before calling the lookup transport");
        assert!(listener.accept().is_err(), "no connection was made");
    }

    #[test]
    fn stop_refuses_web_search_and_direct_get_before_transport() {
        use super::super::{STOPPED, Stop, tools::web_search_with, with_request_stop};
        use std::sync::atomic::Ordering::Relaxed;

        let stop = Stop::default();
        with_request_stop(stop.clone(), || {
            stop.store(true, Relaxed);
            let lookup = web_search_with("Example app cache", |_| panic!("a stopped lookup reached transport"));
            assert_eq!(lookup.unwrap_err(), STOPPED);
            // An invalid URL guarantees the test can never connect, even if the gate regresses.
            let direct = get("not a URL", &[], Duration::from_secs(1));
            assert_eq!(direct.err().as_deref(), Some(STOPPED));
        });
    }

    #[test]
    fn sse_lines() {
        let mut s = Sse::default();
        assert!(s.feed(b"event: x\ndata: {\"a\":").is_empty());
        assert_eq!(s.feed(b"1}\r\n\ndata: [DONE]\n"), vec!["{\"a\":1}".to_string(), "[DONE]".to_string()]);
    }

    #[test]
    fn urls() {
        assert_eq!(split_url("https://api.anthropic.com/v1/messages").unwrap(), (true, "api.anthropic.com".into(), 443, "/v1/messages".into()));
        assert_eq!(split_url("http://localhost:11434/v1/chat/completions").unwrap(), (false, "localhost".into(), 11434, "/v1/chat/completions".into()));
        assert_eq!(split_url("http://127.0.0.1:1234").unwrap().3, "/");
        assert!(split_url("ftp://x").is_err() && split_url("http://:80/").is_err());
        assert_eq!(split_url("http://[::1]").unwrap(), (false, "::1".into(), 80, "/".into()));
        assert_eq!(split_url("http://[::1]:11434/v1").unwrap().2, 11434);
        assert_eq!(split_url("https://example.com?q=x").unwrap().3, "/?q=x");
        for invalid in ["http://[::1", "http://::1/", "http://[::1]extra", "http://[127.0.0.1]/",
            "http://user@host/", "http://host:0/", "http://host:/", "http://host:+80/", "http://host:65536/",
            "http://host:80:90/", "http://host /", "http://host\r\n/", "http://host\\evil/",
            "http://host%2Eevil/", "http://-host/", "http://host..example/", "http://127.1/", "http://host/#fragment"] {
            assert!(split_url(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    #[ignore = "WinHTTP integration test opens a real loopback connection"]
    fn posts_to_a_local_server() {
        let _one = NET.lock().unwrap_or_else(|e| e.into_inner());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut len = 0;
            let mut saw_key = false;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let l = line.to_ascii_lowercase();
                if let Some(v) = l.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                saw_key |= l.starts_with("x-api-key: secret");
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let reply = format!("{{\"echo\": {}, \"key\": {saw_key}}}", String::from_utf8(body).unwrap());
            write!(s, "HTTP/1.1 429 Too Many\r\nRetry-After: 7\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        });
        let r = post(&format!("http://127.0.0.1:{port}/v1/x"), &[("x-api-key", "secret\r\nEvil: 1".into())], b"{\"a\":1}", Duration::from_secs(10)).unwrap();
        server.join().unwrap();
        assert_eq!(r.status, 429);
        assert_eq!(r.retry_after, Some(7));
        assert!(r.body.contains("\"echo\": {\"a\":1}") && r.body.contains("\"key\": true"), "{}", r.body);
    }
}

#[cfg(test)]
mod host_tests {
    use super::host_allowed;

    #[test]
    fn hosts() {
        let h = ["github.com", ".githubusercontent.com"];
        assert!(host_allowed("github.com", &h));
        assert!(host_allowed("release-assets.githubusercontent.com", &h));
        assert!(host_allowed("OBJECTS.githubusercontent.com", &h));
        assert!(!host_allowed("githubusercontent.com", &h));
        assert!(!host_allowed("evilgithubusercontent.com", &h));
        assert!(!host_allowed("github.com.evil.net", &h));
        assert!(!host_allowed("api.github.com", &h));
    }
}
