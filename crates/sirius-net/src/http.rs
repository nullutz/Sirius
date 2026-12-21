//! Bounded synchronous WinHTTP GET client with automatic Windows proxy,
//! decompression, conditional ETag/Last-Modified requests, and size limits.
use std::ffi::c_void;
use windows::{
    Win32::Networking::WinHttp::*,
    core::{HSTRING, PCWSTR, PWSTR},
};

const USER_AGENT: &str = "SiriusWorkspace/2.6";

#[derive(Clone, Debug)]
pub struct Request<'a> {
    pub url: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    pub if_none_match: Option<&'a str>,
    pub if_modified_since: Option<&'a str>,
    pub timeout_ms: i32,
    pub max_bytes: usize,
}

impl<'a> Request<'a> {
    pub fn get(url: &'a str) -> Self {
        Self {
            url,
            headers: &[],
            if_none_match: None,
            if_modified_since: None,
            timeout_ms: 10_000,
            max_bytes: 4 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    Ok {
        status: u16,
        body: Vec<u8>,
        etag: Option<String>,
        last_modified: Option<String>,
    },
    NotModified,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedUrl {
    pub https: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

pub fn parse_url(raw: &str) -> Result<ParsedUrl, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 8192 || trimmed.chars().any(char::is_control) {
        return Err("URL 无效".into());
    }
    let normalized = if let Some(rest) = trimmed.strip_prefix("webcal://") {
        format!("https://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("webcals://") {
        format!("https://{rest}")
    } else {
        trimmed.to_owned()
    };
    let (https, rest) = if let Some(r) = normalized.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = normalized.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("仅支持 http://、https:// 或 webcal:// 链接".into());
    };
    let (authority, path) = match rest.find(['/', '?']) {
        Some(idx) => {
            let (a, p) = rest.split_at(idx);
            let p = if p.starts_with('?') {
                format!("/{p}")
            } else {
                p.to_owned()
            };
            (a, p)
        }
        None => (rest, "/".to_owned()),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err("URL 主机名无效".into());
    }
    let default_port = if https { 443 } else { 80 };
    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((ipv6, tail)) = bracketed.split_once(']') else {
            return Err("IPv6 主机格式无效".into());
        };
        let port = if let Some(p) = tail.strip_prefix(':') {
            p.parse::<u16>().map_err(|_| "端口无效".to_owned())?
        } else if tail.is_empty() {
            default_port
        } else {
            return Err("主机端口格式无效".into());
        };
        (format!("[{ipv6}]"), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        let port = p.parse::<u16>().map_err(|_| "端口无效".to_owned())?;
        (h.to_owned(), port)
    } else {
        (authority.to_owned(), default_port)
    };
    if host.is_empty() {
        return Err("URL 主机名为空".into());
    }
    Ok(ParsedUrl {
        https,
        host,
        port,
        path,
    })
}

pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{byte:02X}");
        }
    }
    out
}

struct Handle(*mut c_void);
impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, String> {
        if raw.is_null() {
            Err(std::io::Error::last_os_error().to_string())
        } else {
            Ok(Self(raw))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn query_header(req: *mut c_void, flag: u32) -> Option<String> {
    let mut len = 0u32;
    unsafe {
        let _ = WinHttpQueryHeaders(req, flag, PCWSTR::null(), None, &mut len, std::ptr::null_mut());
    }
    if len == 0 || len > 16_384 {
        return None;
    }
    let mut buf = vec![0u16; (len as usize).div_ceil(2)];
    let ok = unsafe {
        WinHttpQueryHeaders(
            req,
            flag,
            PCWSTR::null(),
            Some(buf.as_mut_ptr().cast()),
            &mut len,
            std::ptr::null_mut(),
        )
    };
    if ok.is_err() {
        return None;
    }
    let units = (len as usize / 2).min(buf.len());
    let text = String::from_utf16_lossy(&buf[..units]);
    let trimmed = text.trim_end_matches('\0').trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn query_status(req: *mut c_void) -> Result<u16, String> {
    let mut code = 0u32;
    let mut len = size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut code).cast()),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(code as u16)
}

pub fn get(req: &Request<'_>) -> Result<Response, String> {
    let parsed = parse_url(req.url)?;
    let agent = HSTRING::from(USER_AGENT);
    let session = Handle::new(unsafe {
        WinHttpOpen(
            &agent,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    })?;
    let timeout = req.timeout_ms.clamp(1_000, 60_000);
    unsafe {
        let _ = WinHttpSetTimeouts(session.0, timeout, timeout, timeout, timeout);
        let decomp: u32 = WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE;
        let _ = WinHttpSetOption(
            Some(session.0),
            WINHTTP_OPTION_DECOMPRESSION,
            Some(&decomp.to_ne_bytes()),
        );
    }
    let host = HSTRING::from(parsed.host.as_str());
    let conn = Handle::new(unsafe { WinHttpConnect(session.0, &host, parsed.port, 0) })?;
    let verb = HSTRING::from("GET");
    let path = HSTRING::from(parsed.path.as_str());
    let flags = if parsed.https {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };
    let hreq = Handle::new(unsafe {
        WinHttpOpenRequest(
            conn.0,
            &verb,
            &path,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null_mut(),
            flags,
        )
    })?;

    let mut extra = String::new();
    for &(k, v) in req.headers {
        if !k.chars().any(char::is_control) && !v.chars().any(char::is_control) {
            extra.push_str(k);
            extra.push_str(": ");
            extra.push_str(v);
            extra.push_str("\r\n");
        }
    }
    if let Some(etag) = req.if_none_match
        && !etag.chars().any(char::is_control)
    {
        extra.push_str("If-None-Match: ");
        extra.push_str(etag);
        extra.push_str("\r\n");
    }
    if let Some(lm) = req.if_modified_since
        && !lm.chars().any(char::is_control)
    {
        extra.push_str("If-Modified-Since: ");
        extra.push_str(lm);
        extra.push_str("\r\n");
    }
    let extra_h = if extra.is_empty() {
        None
    } else {
        Some(HSTRING::from(extra))
    };

    unsafe {
        let header_slice = extra_h.as_deref();
        WinHttpSendRequest(hreq.0, header_slice, None, 0, 0, 0).map_err(|e| e.to_string())?;
        WinHttpReceiveResponse(hreq.0, std::ptr::null_mut()).map_err(|e| e.to_string())?;
    }

    let status = query_status(hreq.0)?;
    if status == 304 {
        return Ok(Response::NotModified);
    }

    let etag = query_header(hreq.0, WINHTTP_QUERY_ETAG);
    let last_modified = query_header(hreq.0, WINHTTP_QUERY_LAST_MODIFIED);

    let mut body = Vec::new();
    let mut chunk = [0u8; 16_384];
    loop {
        let mut avail = 0u32;
        unsafe {
            WinHttpQueryDataAvailable(hreq.0, &mut avail).map_err(|e| e.to_string())?;
        }
        if avail == 0 {
            break;
        }
        let mut remaining = avail as usize;
        while remaining > 0 {
            let want = remaining.min(chunk.len());
            let mut read = 0u32;
            unsafe {
                WinHttpReadData(hreq.0, chunk.as_mut_ptr().cast(), want as u32, &mut read)
                    .map_err(|e| e.to_string())?;
            }
            if read == 0 {
                break;
            }
            let n = read as usize;
            if body.len().saturating_add(n) > req.max_bytes {
                return Err("响应内容超过大小上限".into());
            }
            body.extend_from_slice(&chunk[..n]);
            remaining = remaining.saturating_sub(n);
        }
    }

    // Keep PWSTR imported cleanly only if needed later; silence unused warning.
    let _ = PWSTR::null();

    Ok(Response::Ok {
        status,
        body,
        etag,
        last_modified,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_and_webcal_urls() {
        let u = parse_url("https://calendar.google.com/calendar/ical/abc%40gmail.com/basic.ics")
            .unwrap();
        assert!(u.https);
        assert_eq!(u.host, "calendar.google.com");
        assert_eq!(u.port, 443);
        assert_eq!(u.path, "/calendar/ical/abc%40gmail.com/basic.ics");

        let w = parse_url("webcal://outlook.live.com/owa/calendar/123/reachcalendar.ics").unwrap();
        assert!(w.https);
        assert_eq!(w.host, "outlook.live.com");
        assert_eq!(w.port, 443);

        let local = parse_url("http://127.0.0.1:8080/test?x=1").unwrap();
        assert!(!local.https);
        assert_eq!(local.host, "127.0.0.1");
        assert_eq!(local.port, 8080);
        assert_eq!(local.path, "/test?x=1");

        assert!(parse_url("file:///C:/secret.txt").is_err());
        assert!(parse_url("https://user:pass@example.com/a").is_err());
        assert!(parse_url("https://example.com/\r\nX-Inject: 1").is_err());
    }

    #[test]
    fn percent_encodes_utf8_and_reserved_chars() {
        assert_eq!(percent_encode("周杰伦 晴天"), "%E5%91%A8%E6%9D%B0%E4%BC%A6%20%E6%99%B4%E5%A4%A9");
        assert_eq!(percent_encode("A-B_C.1~"), "A-B_C.1~");
    }
}
