//! HTTP(S) client on WinHTTP (winhttp.dll), replacing `curl.exe` for all
//! downloads: JSON/text requests and file downloads with progress, retries,
//! timeouts, system proxy settings and cancellation.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HttpError {
    /// Connection-level failure: DNS, TCP, TLS, timeout, WinHTTP error.
    Network,
    /// The server answered with a non-success HTTP status.
    Http(u16),
    /// Local error: destination file cannot be written or the operation was
    /// cancelled by the caller.
    Local,
}

impl From<HttpError> for NetError {
    fn from(e: HttpError) -> NetError {
        match e {
            HttpError::Network => NetError::GithubUnavailable,
            HttpError::Http(_) | HttpError::Local => NetError::Failed,
        }
    }
}

#[link(name = "winhttp", kind = "raw-dylib")]
extern "system" {
    fn WinHttpOpen(
        agent: *const u16,
        access_type: u32,
        proxy: *const u16,
        bypass: *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpConnect(session: Handle, server: *const u16, port: u16, reserved: u32) -> Handle;
    fn WinHttpOpenRequest(
        connect: Handle,
        verb: *const u16,
        object: *const u16,
        version: *const u16,
        referrer: *const u16,
        accept_types: *const *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpSetTimeouts(
        handle: Handle,
        resolve_ms: i32,
        connect_ms: i32,
        send_ms: i32,
        receive_ms: i32,
    ) -> i32;
    fn WinHttpSendRequest(
        request: Handle,
        headers: *const u16,
        headers_len: u32,
        optional: *const core::ffi::c_void,
        optional_len: u32,
        total_len: u32,
        context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(request: Handle, reserved: *mut core::ffi::c_void) -> i32;
    fn WinHttpQueryHeaders(
        request: Handle,
        info_level: u32,
        name: *const u16,
        buffer: *mut core::ffi::c_void,
        buffer_len: *mut u32,
        index: *mut u32,
    ) -> i32;
    fn WinHttpQueryDataAvailable(request: Handle, available: *mut u32) -> i32;
    fn WinHttpReadData(
        request: Handle,
        buffer: *mut core::ffi::c_void,
        to_read: u32,
        read: *mut u32,
    ) -> i32;
    fn WinHttpCloseHandle(handle: Handle) -> i32;
}

const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_CONTENT_LENGTH: u32 = 5;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

struct WinHandle(Handle);

impl Drop for WinHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

struct Response {
    // Field order is the drop order: request first, then connect, then session.
    request: WinHandle,
    _connect: WinHandle,
    _session: WinHandle,
    content_length: Option<u64>,
}

/// Splits an absolute http(s) URL into `(https, host, port, path_and_query)`.
fn split_url(url: &str) -> Option<(bool, String, u16, String)> {
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return None;
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].to_string()),
        None => (rest, "/".to_string()),
    };
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        let end = stripped.find(']')?;
        let host = &stripped[..end];
        let after = &stripped[end + 1..];
        let port = if let Some(p) = after.strip_prefix(':') {
            p.parse::<u16>().ok()?
        } else if after.is_empty() {
            if https {
                443
            } else {
                80
            }
        } else {
            return None;
        };
        (host.to_string(), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h.to_string(), p.parse::<u16>().ok()?)
    } else {
        (
            authority.to_string(),
            if https { 443 } else { 80 },
        )
    };
    if host.is_empty() {
        return None;
    }
    Some((https, host, port, path))
}

fn open_request(
    url: &str,
    headers: &[(&str, &str)],
    user_agent: Option<&str>,
    timeout_secs: u32,
) -> Result<Response, HttpError> {
    let (https, host, port, path) = split_url(url).ok_or(HttpError::Network)?;
    let ua = user_agent.unwrap_or("ZapretDeck");
    let ua_w = wide(ua);
    let mut session = unsafe {
        WinHttpOpen(
            ua_w.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if session.is_null() {
        // Older Windows without automatic proxy support.
        session = unsafe {
            WinHttpOpen(
                ua_w.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
    }
    if session.is_null() {
        return Err(HttpError::Network);
    }
    let session = WinHandle(session);
    let t = if timeout_secs == 0 { 30 } else { timeout_secs.min(600) };
    let io_ms = (t.clamp(3, 10) * 1000) as i32;
    unsafe {
        WinHttpSetTimeouts(session.0, io_ms, io_ms, io_ms, 20_000);
    }
    let host_w = wide(host.as_str());
    let connect = unsafe { WinHttpConnect(session.0, host_w.as_ptr(), port, 0) };
    if connect.is_null() {
        return Err(HttpError::Network);
    }
    let connect = WinHandle(connect);
    let verb_w = wide("GET");
    let path_w = wide(path.as_str());
    let flags = if https { WINHTTP_FLAG_SECURE } else { 0 };
    let req = unsafe {
        WinHttpOpenRequest(
            connect.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        )
    };
    if req.is_null() {
        return Err(HttpError::Network);
    }
    let req = WinHandle(req);
    let mut hdr = String::new();
    for (k, v) in headers {
        hdr.push_str(k);
        hdr.push_str(": ");
        hdr.push_str(v);
        hdr.push_str("\r\n");
    }
    let ok = if hdr.is_empty() {
        unsafe {
            WinHttpSendRequest(
                req.0,
                std::ptr::null(),
                0,
                std::ptr::null(),
                0,
                0,
                0,
            )
        }
    } else {
        let hdr_w = wide(hdr.as_str());
        unsafe {
            WinHttpSendRequest(
                req.0,
                hdr_w.as_ptr(),
                u32::MAX,
                std::ptr::null(),
                0,
                0,
                0,
            )
        }
    };
    if ok == 0 {
        return Err(HttpError::Network);
    }
    if unsafe { WinHttpReceiveResponse(req.0, std::ptr::null_mut()) } == 0 {
        return Err(HttpError::Network);
    }
    let mut status: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    let q = unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_FLAG_NUMBER | WINHTTP_QUERY_STATUS_CODE,
            std::ptr::null(),
            &mut status as *mut u32 as *mut core::ffi::c_void,
            &mut len,
            std::ptr::null_mut(),
        )
    };
    if q == 0 {
        return Err(HttpError::Network);
    }
    if status >= 400 {
        return Err(HttpError::Http(status as u16));
    }
    let mut cl: u32 = 0;
    let mut cl_len = std::mem::size_of::<u32>() as u32;
    let q = unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_FLAG_NUMBER | WINHTTP_QUERY_CONTENT_LENGTH,
            std::ptr::null(),
            &mut cl as *mut u32 as *mut core::ffi::c_void,
            &mut cl_len,
            std::ptr::null_mut(),
        )
    };
    let content_length = if q != 0 && cl > 0 { Some(cl as u64) } else { None };
    Ok(Response {
        request: req,
        _connect: connect,
        _session: session,
        content_length,
    })
}

fn pump(
    resp: &Response,
    deadline: Option<Instant>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Option<f32>),
    mut on_chunk: impl FnMut(&[u8]) -> Result<(), HttpError>,
) -> Result<u64, HttpError> {
    let total = resp.content_length;
    if total.is_none() {
        on_progress(None);
    }
    let mut got: u64 = 0;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(HttpError::Local);
        }
        if let Some(dl) = deadline {
            if Instant::now() >= dl {
                return Err(HttpError::Network);
            }
        }
        let mut avail: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(resp.request.0, &mut avail) } == 0 {
            return Err(HttpError::Network);
        }
        if avail == 0 {
            break;
        }
        let to_read = avail.min(buf.len() as u32);
        let mut read: u32 = 0;
        if unsafe {
            WinHttpReadData(
                resp.request.0,
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                to_read,
                &mut read,
            )
        } == 0
        {
            return Err(HttpError::Network);
        }
        if read == 0 {
            break;
        }
        on_chunk(&buf[..read as usize])?;
        got += read as u64;
        if let Some(t) = total {
            on_progress(Some((got as f32 / t as f32).clamp(0.0, 0.999)));
        }
    }
    on_progress(Some(1.0));
    Ok(got)
}

/// Availability probe: connects, sends the request and waits for the response
/// headers, then closes the connection without reading the body. Any HTTP
/// status below 400 counts as success (3xx redirects included); network/DNS/
/// TLS errors and 4xx/5xx fail with an error.
pub fn http_probe(url: &str, timeout_secs: u32) -> Result<(), HttpError> {
    open_request(url, &[], Some("ZapretDeck"), timeout_secs).map(|_| ())
}

/// GET request returning the response body (bounded by `max_bytes` when it is
/// greater than zero).
pub fn http_get_bytes(
    url: &str,
    headers: &[(&str, &str)],
    user_agent: Option<&str>,
    timeout_secs: u32,
    max_bytes: usize,
) -> Result<Vec<u8>, HttpError> {
    let resp = open_request(url, headers, user_agent, timeout_secs)?;
    let deadline = if timeout_secs > 0 {
        Some(Instant::now() + Duration::from_secs(timeout_secs as u64))
    } else {
        None
    };
    let mut out: Vec<u8> = Vec::new();
    let mut no_progress = |_: Option<f32>| {};
    pump(&resp, deadline, &AtomicBool::new(false), &mut no_progress, |chunk| {
        if max_bytes > 0 && out.len() + chunk.len() > max_bytes {
            return Err(HttpError::Local);
        }
        out.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(out)
}

/// GET request returning a UTF-8 text body.
pub fn http_get_text(
    url: &str,
    headers: &[(&str, &str)],
    user_agent: Option<&str>,
    timeout_secs: u32,
) -> Result<String, HttpError> {
    let bytes = http_get_bytes(url, headers, user_agent, timeout_secs, 0)?;
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

fn download_once(
    url: &str,
    dest: &Path,
    headers: &[(&str, &str)],
    user_agent: Option<&str>,
    max_time_secs: u32,
    on_progress: &mut dyn FnMut(Option<f32>),
    cancel: &AtomicBool,
) -> Result<(), HttpError> {
    let resp = open_request(url, headers, user_agent, max_time_secs)?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|_| HttpError::Local)?;
    }
    let mut file = fs::File::create(dest).map_err(|_| HttpError::Local)?;
    let deadline = if max_time_secs > 0 {
        Some(Instant::now() + Duration::from_secs(max_time_secs as u64))
    } else {
        None
    };
    let mut write_failed = false;
    let res = pump(
        &resp,
        deadline,
        cancel,
        on_progress,
        |chunk| match file.write_all(chunk) {
            Ok(()) => Ok(()),
            Err(_) => {
                write_failed = true;
                Err(HttpError::Local)
            }
        },
    );
    if write_failed || res.is_err() {
        drop(file);
        let _ = fs::remove_file(dest);
        return Err(if write_failed {
            HttpError::Local
        } else {
            res.err().unwrap_or(HttpError::Network)
        });
    }
    Ok(())
}

/// Downloads `url` to `dest` with progress, retries and cancellation. Network
/// failures are retried `retries` times; HTTP errors (4xx/5xx) and local errors
/// are not. The partial file is removed on failure.
pub fn http_download(
    url: &str,
    dest: &Path,
    user_agent: Option<&str>,
    headers: &[(&str, &str)],
    max_time_secs: u32,
    retries: u32,
    on_progress: &mut dyn FnMut(Option<f32>),
    cancel: &AtomicBool,
) -> Result<(), HttpError> {
    let attempts = retries.saturating_add(1).max(1);
    let mut last = HttpError::Network;
    for attempt in 0..attempts {
        if cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_file(dest);
            return Err(HttpError::Local);
        }
        match download_once(
            url,
            dest,
            headers,
            user_agent,
            max_time_secs,
            on_progress,
            cancel,
        ) {
            Ok(()) => return Ok(()),
            Err(e) => {
                let _ = fs::remove_file(dest);
                last = e;
                if matches!(e, HttpError::Http(_)) || matches!(e, HttpError::Local) {
                    return Err(e);
                }
                if cancel.load(Ordering::Relaxed) {
                    return Err(HttpError::Local);
                }
                if attempt + 1 < attempts {
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_url_handles_schemes_ports_and_paths() {
        assert_eq!(
            split_url("https://raw.githubusercontent.com/a/b/c.txt"),
            Some((
                true,
                "raw.githubusercontent.com".into(),
                443,
                "/a/b/c.txt".into()
            ))
        );
        assert_eq!(
            split_url("http://example.com:8080/x?y=1"),
            Some((false, "example.com".into(), 8080, "/x?y=1".into()))
        );
        assert_eq!(
            split_url("https://example.com"),
            Some((true, "example.com".into(), 443, "/".into()))
        );
        assert_eq!(
            split_url("https://example.com/"),
            Some((true, "example.com".into(), 443, "/".into()))
        );
        assert_eq!(split_url("ftp://example.com/x"), None);
        assert_eq!(split_url("https:///path"), None);
    }

    #[test]
    fn http_error_maps_to_net_error() {
        assert_eq!(NetError::from(HttpError::Network), NetError::GithubUnavailable);
        assert_eq!(NetError::from(HttpError::Http(404)), NetError::Failed);
        assert_eq!(NetError::from(HttpError::Local), NetError::Failed);
    }

    #[test]
    #[ignore = "network smoke test: WinHTTP text, 404 and file download with progress"]
    fn winhttp_smoke_text_and_download() {
        let url = "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/refs/heads/main/.service/version.txt";
        let text = http_get_text(url, &[], Some("ZapretDeck"), 20).expect("text");
        assert!(!text.trim().is_empty());
        let missing = "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/refs/heads/main/.service/does-not-exist-xyz";
        assert!(matches!(
            http_get_text(missing, &[], None, 20),
            Err(HttpError::Http(404))
        ));
        let dest = std::env::temp_dir().join(format!(
            "zapretdeck-http-test-{}.txt",
            std::process::id()
        ));
        let cancel = AtomicBool::new(false);
        let mut progress = Vec::new();
        http_download(
            url,
            &dest,
            Some("ZapretDeck"),
            &[],
            20,
            1,
            &mut |f| progress.push(f),
            &cancel,
        )
        .expect("download");
        let downloaded = fs::read_to_string(&dest).unwrap();
        assert_eq!(downloaded.trim(), text.trim());
        assert!(progress.last() == Some(&Some(1.0)));
        let _ = fs::remove_file(&dest);
    }
}
