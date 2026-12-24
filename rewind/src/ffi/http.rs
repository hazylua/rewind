use std::ffi::c_void;
use std::io;

use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_DISABLE_REDIRECTS,
    WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_CUSTOM, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpWriteData,
};
use windows::Win32::System::Diagnostics::Debug::{
    FORMAT_MESSAGE_FROM_HMODULE, FORMAT_MESSAGE_IGNORE_INSERTS, FormatMessageW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::messages::message;

const PROGRAM: &str = concat!("rewind/", env!("CARGO_PKG_VERSION"));
const OK: u32 = 200;
const CHUNK: usize = 64 * 1024;
const LONGEST_ANSWER: usize = 1 << 20;
const LONGEST_HEADER: usize = 8 * 1024;
const WINHTTP_ERRORS: std::ops::Range<u32> = 12_000..12_200;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("HTTP {0}")]
    Status(u32),
    #[error("{}", describe(.0))]
    Windows(#[from] windows::core::Error),
    #[error(transparent)]
    Address(#[from] io::Error),
    #[error("{}", message!("update.tooLong", megabytes = .0 / 1_000_000))]
    TooLong(usize),
    #[error("stopped")]
    Stopped,
}

pub struct Progress {
    pub received: usize,
    pub length: Option<usize>,
}

pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    pub body: &'a [u8],
}

pub struct Answer {
    pub status: u32,
    pub location: Option<String>,
    pub range: Option<String>,
    pub body: Vec<u8>,
}

struct Address<'a> {
    host: &'a str,
    port: u16,
    path: &'a str,
    flags: WINHTTP_OPEN_REQUEST_FLAGS,
}

struct Handle(*mut c_void);

struct Exchange {
    request: Handle,
    _connection: Handle,
    _session: Handle,
}

pub fn get(url: &str, limit: usize, go_on: impl FnMut(Progress) -> bool) -> Result<Vec<u8>, Error> {
    let exchange = Exchange::open("GET", url)?;
    let request = &exchange.request;
    // SAFETY: the request is open, and everything else may be left out.
    unsafe { WinHttpSendRequest(request.0, None, None, 0, 0, 0)? };
    request.wait_for_answer()?;
    match request.number(WINHTTP_QUERY_STATUS_CODE)? {
        OK => {}
        status => return Err(Error::Status(status)),
    }
    request.body(limit, go_on)
}

pub fn send(request: &Request, mut go_on: impl FnMut(usize) -> bool) -> Result<Answer, Error> {
    let Request { method, url, headers, body } = request;
    let exchange = Exchange::open(method, url)?;
    let request = &exchange.request;
    let headers: String =
        headers.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect();
    let headers: Vec<u16> = headers.encode_utf16().collect();
    let length = u32::try_from(body.len()).map_err(|_| Error::TooLong(body.len()))?;
    // SAFETY: the request is open, and the option is a `u32` as this one needs.
    // The headers are a slice with its length, and the body follows below.
    unsafe {
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&WINHTTP_DISABLE_REDIRECTS.to_ne_bytes()),
        )?;
        if !headers.is_empty() {
            WinHttpAddRequestHeaders(request.0, &headers, WINHTTP_ADDREQ_FLAG_ADD)?;
        }
        WinHttpSendRequest(request.0, None, None, 0, length, 0)?;
    }
    let mut sent = 0;
    while go_on(sent) {
        if sent == body.len() {
            request.wait_for_answer()?;
            return Ok(Answer {
                status: request.number(WINHTTP_QUERY_STATUS_CODE)?,
                location: request.text(w!("Location")),
                range: request.text(w!("Range")),
                body: request.body(LONGEST_ANSWER, |_| true)?,
            });
        }
        sent += request.write(&body[sent..body.len().min(sent + CHUNK)])?;
    }
    Err(Error::Stopped)
}

impl Exchange {
    fn open(method: &str, url: &str) -> Result<Self, Error> {
        let Address { host, port, path, flags } = Address::of(url)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, url.to_owned()))?;
        // SAFETY: each call gets a handle that is still open, in the order WinHTTP needs,
        // strings that end with a zero and outlive the call, and null where that is allowed.
        unsafe {
            let session = Handle::opened(WinHttpOpen(
                &HSTRING::from(PROGRAM),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ))?;
            let connection =
                Handle::opened(WinHttpConnect(session.0, &HSTRING::from(host), port, 0))?;
            let request = Handle::opened(WinHttpOpenRequest(
                connection.0,
                &HSTRING::from(method),
                &HSTRING::from(path),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            ))?;
            Ok(Self { request, _connection: connection, _session: session })
        }
    }
}

impl<'a> Address<'a> {
    fn of(url: &'a str) -> Option<Self> {
        let (scheme, rest) = url.split_once("://")?;
        let (host, path) = rest.split_at(rest.find('/')?);
        let (default_port, flags) = match scheme {
            "https" => (443, WINHTTP_FLAG_SECURE),
            "http" => (80, WINHTTP_OPEN_REQUEST_FLAGS(0)),
            _ => return None,
        };
        let (host, port) = match host.split_once(':') {
            Some((host, port)) => (host, port.parse().ok()?),
            None => (host, default_port),
        };
        Some(Self { host, port, path, flags })
    }
}

impl Handle {
    fn opened(handle: *mut c_void) -> windows::core::Result<Self> {
        if handle.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        Ok(Self(handle))
    }

    fn wait_for_answer(&self) -> windows::core::Result<()> {
        // SAFETY: the request is open and was sent.
        unsafe { WinHttpReceiveResponse(self.0, std::ptr::null_mut()) }
    }

    fn body(
        &self,
        limit: usize,
        mut go_on: impl FnMut(Progress) -> bool,
    ) -> Result<Vec<u8>, Error> {
        let length = self.number(WINHTTP_QUERY_CONTENT_LENGTH).ok().map(|length| length as usize);
        if let Some(length) = length.filter(|length| *length > limit) {
            return Err(Error::TooLong(length));
        }
        let mut body = Vec::with_capacity(length.unwrap_or(0));
        loop {
            if !go_on(Progress { received: body.len(), length }) {
                return Err(Error::Stopped);
            }
            let chunk = self.read()?;
            if chunk.is_empty() {
                return Ok(body);
            }
            body.extend(chunk);
            if body.len() > limit {
                return Err(Error::TooLong(body.len()));
            }
        }
    }

    fn write(&self, part: &[u8]) -> windows::core::Result<usize> {
        let mut written = 0;
        // SAFETY: the request was sent and waits for its body, and the pointer and size
        // describe `part`.
        unsafe {
            WinHttpWriteData(
                self.0,
                Some(part.as_ptr().cast()),
                part.len() as u32,
                &raw mut written,
            )?;
        }
        Ok(written as usize)
    }

    fn text(&self, header: PCWSTR) -> Option<String> {
        let mut text = vec![0u16; LONGEST_HEADER];
        let mut bytes = (text.len() * size_of::<u16>()) as u32;
        // SAFETY: the request is open, the name ends with a zero, and the pointer and size
        // describe `text`.
        let found = unsafe {
            WinHttpQueryHeaders(
                self.0,
                WINHTTP_QUERY_CUSTOM,
                header,
                Some(text.as_mut_ptr().cast()),
                &raw mut bytes,
                std::ptr::null_mut(),
            )
        };
        found.ok()?;
        Some(String::from_utf16_lossy(&text[..bytes as usize / size_of::<u16>()]))
    }

    fn number(&self, header: u32) -> windows::core::Result<u32> {
        let mut number = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: the request is open, and the pointer and size describe a live local
        // `u32`, which is what this flag asks for.
        unsafe {
            WinHttpQueryHeaders(
                self.0,
                header | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&raw mut number).cast()),
                &raw mut size,
                std::ptr::null_mut(),
            )?;
        }
        Ok(number)
    }

    fn read(&self) -> windows::core::Result<Vec<u8>> {
        let mut chunk = vec![0; CHUNK];
        let mut read = 0;
        // SAFETY: the request is open, and the pointer and size describe `chunk`.
        unsafe {
            WinHttpReadData(self.0, chunk.as_mut_ptr().cast(), CHUNK as u32, &raw mut read)?;
        }
        chunk.truncate(read as usize);
        Ok(chunk)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is open, and nothing uses it after this.
        let closed = unsafe { WinHttpCloseHandle(self.0) };
        if let Err(error) = closed {
            tracing::warn!(%error, "can't close a connection");
        }
    }
}

fn describe(error: &windows::core::Error) -> String {
    let number = error.code().0 as u32 & 0xffff;
    if !WINHTTP_ERRORS.contains(&number) {
        return error.message();
    }
    let mut text = [0u16; 512];
    // SAFETY: the pointer and size describe a live local, WinHTTP stays loaded because
    // rewind links to it, and nothing is inserted, so no arguments are read.
    let length = unsafe {
        let library = GetModuleHandleW(w!("winhttp.dll")).unwrap_or_default();
        FormatMessageW(
            FORMAT_MESSAGE_FROM_HMODULE | FORMAT_MESSAGE_IGNORE_INSERTS,
            Some(library.0),
            number,
            0,
            PWSTR(text.as_mut_ptr()),
            text.len() as u32,
            None,
        )
    };
    match String::from_utf16_lossy(&text[..length as usize]).trim() {
        "" => error.to_string(),
        text => text.trim_end_matches('.').to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    fn serve(answer: String) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/some/file?a=1", listener.local_addr().unwrap());
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 2048];
            let read = stream.read(&mut request).unwrap();
            let request = String::from_utf8_lossy(&request[..read]).into_owned();
            assert!(request.starts_with("GET /some/file?a=1 HTTP/1.1\r\n"), "{request}");
            assert!(request.contains("User-Agent: rewind/"), "{request}");
            stream.write_all(answer.as_bytes()).unwrap();
        });
        url
    }

    fn found(body: &str) -> String {
        let length = body.len();
        format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}")
    }

    #[test]
    fn downloads_a_file_and_says_how_far_it_is() {
        let body = "rewind".repeat(50_000);
        let mut seen = Vec::new();
        let downloaded = get(&serve(found(&body)), body.len(), |progress| {
            assert_eq!(progress.length, Some(body.len()));
            seen.push(progress.received);
            true
        });
        assert_eq!(downloaded.unwrap(), body.as_bytes());
        assert!(seen.is_sorted() && seen.first() == Some(&0) && seen.last() == Some(&body.len()));
    }

    #[test]
    fn stops_when_asked_or_when_the_file_is_too_long() {
        assert!(matches!(get(&serve(found("rewind")), 6, |_| false), Err(Error::Stopped)));
        assert!(matches!(get(&serve(found("rewind")), 5, |_| true), Err(Error::TooLong(6))));
        let without_length = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nrewind".to_owned();
        assert!(matches!(get(&serve(without_length), 5, |_| true), Err(Error::TooLong(6))));
    }

    #[test]
    fn says_why_it_failed() {
        let missing = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_owned();
        assert_eq!(get(&serve(missing), 9, |_| true).unwrap_err().to_string(), "HTTP 404");
        let error = get("http://rewind.invalid/", 9, |_| true).unwrap_err().to_string();
        assert!(error.len() > 10 && !error.contains("0x"), "{error}");
        assert!(matches!(get("ftp://a/b", 9, |_| true), Err(Error::Address(_))));
    }

    #[test]
    fn sends_a_body_and_returns_any_answer() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/videos?a=1", listener.local_addr().unwrap());
        let body = b"rewind".repeat(50_000);
        let length = body.len();
        let received = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"rewindrewind") || request.len() < length {
                let mut part = [0; 4096];
                let read = stream.read(&mut part).unwrap();
                request.extend_from_slice(&part[..read]);
            }
            let head = "HTTP/1.1 308 Resume Incomplete\r\nRange: bytes=0-9\r\n";
            write!(stream, "{head}Content-Length: 2\r\nConnection: close\r\n\r\nok").unwrap();
            String::from_utf8(request).unwrap()
        });
        let mut seen = Vec::new();
        let headers = [("X-Name", "a clip"), ("Content-Type", "video/mp4")];
        let request = Request { method: "PUT", url: &url, headers: &headers, body: &body };
        let answer = send(&request, |sent| {
            seen.push(sent);
            true
        })
        .unwrap();
        assert_eq!((answer.status, &*answer.body), (308, &b"ok"[..]));
        assert_eq!((answer.range.as_deref(), answer.location), (Some("bytes=0-9"), None));
        assert!(seen.is_sorted() && seen.first() == Some(&0) && seen.last() == Some(&length));
        let request = received.join().unwrap();
        assert!(request.starts_with("PUT /videos?a=1 HTTP/1.1\r\n"), "{request:.200}");
        assert!(request.contains("X-Name: a clip\r\n"), "{request:.200}");
        assert!(request.contains(&format!("Content-Length: {length}\r\n")), "{request:.200}");
    }

    #[test]
    #[ignore = "it needs the internet"]
    fn downloads_from_github() {
        let url = "https://github.com/hazylua/rewind/raw/main/Cargo.toml";
        let file = get(url, 1_000_000, |_| true).unwrap();
        assert!(String::from_utf8(file).unwrap().starts_with("[workspace]"));
    }
}
