use std::ffi::c_void;
use std::io;

use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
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

struct Address<'a> {
    host: &'a str,
    port: u16,
    path: &'a str,
    flags: WINHTTP_OPEN_REQUEST_FLAGS,
}

struct Handle(*mut c_void);

pub fn get(
    url: &str,
    limit: usize,
    mut go_on: impl FnMut(Progress) -> bool,
) -> Result<Vec<u8>, Error> {
    let Address { host, port, path, flags } = Address::of(url)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, url.to_owned()))?;
    let (host, path) = (HSTRING::from(host), HSTRING::from(path));
    // SAFETY: each call gets handles that are open until the end of this function, in
    // the order WinHTTP needs, strings that end with a zero and outlive the call, and
    // null where that is allowed.
    let request = unsafe {
        let session = Handle::opened(WinHttpOpen(
            &HSTRING::from(PROGRAM),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        let connection = Handle::opened(WinHttpConnect(session.0, &host, port, 0))?;
        let request = Handle::opened(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &path,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        (request, connection, session)
    };
    let request = &request.0;
    match request.number(WINHTTP_QUERY_STATUS_CODE)? {
        OK => {}
        status => return Err(Error::Status(status)),
    }
    let length = request.number(WINHTTP_QUERY_CONTENT_LENGTH).ok().map(|length| length as usize);
    if let Some(length) = length.filter(|length| *length > limit) {
        return Err(Error::TooLong(length));
    }
    let mut body = Vec::with_capacity(length.unwrap_or(0));
    loop {
        if !go_on(Progress { received: body.len(), length }) {
            return Err(Error::Stopped);
        }
        let chunk = request.read()?;
        if chunk.is_empty() {
            return Ok(body);
        }
        body.extend(chunk);
        if body.len() > limit {
            return Err(Error::TooLong(body.len()));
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
    #[ignore = "it needs the internet"]
    fn downloads_from_github() {
        let url = "https://github.com/hazylua/rewind/raw/main/Cargo.toml";
        let file = get(url, 1_000_000, |_| true).unwrap();
        assert!(String::from_utf8(file).unwrap().starts_with("[workspace]"));
    }
}
