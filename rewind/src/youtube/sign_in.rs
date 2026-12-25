use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use rewind_core::youtube::{Consent, ConsentRequest, Tokens, hex};

use super::Error;
use super::account::Account;
use crate::ffi::{hash, random};
use crate::messages::message;
use crate::upload::{GoOn, Stage};

const LOOK: Duration = Duration::from_millis(100);
const PATIENCE: Duration = Duration::from_secs(2);
const LONGEST_REQUEST: u64 = 16 * 1024;

pub fn ask(account: &Account, go_on: GoOn) -> Result<Tokens, Error> {
    if !go_on(Stage::SigningIn) {
        return Err(Error::Stopped);
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(Error::CantListen)?;
    let address = listener.local_addr().map_err(Error::CantListen)?;
    let redirect = format!("http://{address}");
    let (verifier, state) = (hex(&random::bytes::<32>()?), hex(&random::bytes::<16>()?));
    let request = ConsentRequest {
        client_id: &account.client_id,
        redirect: &redirect,
        verifier_sha256: &hash::sha256(verifier.as_bytes())?,
        state: &state,
    };
    (account.open_page)(&request.url());
    match wait_for_consent(&listener, &state, go_on)? {
        Consent::Refused { error } => Err(Error::NotAllowed(error)),
        Consent::Given { code } => account.ask_for_tokens(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &verifier),
            ("redirect_uri", &redirect),
        ]),
    }
}

fn wait_for_consent(listener: &TcpListener, state: &str, go_on: GoOn) -> Result<Consent, Error> {
    listener.set_nonblocking(true).map_err(Error::CantListen)?;
    while go_on(Stage::SigningIn) {
        match listener.accept() {
            Ok((stream, _)) => match consent_in(stream, state) {
                Ok(Some(consent)) => return Ok(consent),
                Ok(None) => {}
                Err(error) => tracing::debug!(%error, "a request to the sign-in page broke off"),
            },
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => thread::sleep(LOOK),
            Err(error) => return Err(Error::CantListen(error)),
        }
    }
    Err(Error::Stopped)
}

fn consent_in(stream: TcpStream, state: &str) -> io::Result<Option<Consent>> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    let mut lines = BufReader::new((&stream).take(LONGEST_REQUEST)).lines();
    let request = lines.next().transpose()?.unwrap_or_default();
    for line in lines {
        if line?.is_empty() {
            break;
        }
    }
    let consent = Consent::from_request(&request, state);
    let (status, text) = match &consent {
        Some(_) => ("200 OK", message!("youtube.backToRewind")),
        None => ("404 Not Found", ""),
    };
    let page = format!("<!doctype html><meta charset=utf-8><title>rewind</title><p>{text}</p>");
    let length = page.len();
    let head = format!("HTTP/1.0 {status}\r\nContent-Type: text/html\r\nContent-Length: {length}");
    if let Err(error) = write!(&stream, "{head}\r\n\r\n{page}") {
        tracing::debug!(%error, "the browser didn't wait for the page");
    }
    Ok(consent)
}
