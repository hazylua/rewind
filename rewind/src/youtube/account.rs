use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use std::{fs, io, thread};

use rewind_core::youtube::{Refusal, Tokens, form};

use super::{Error, sign_in};
use crate::ffi::http::{self, Request};
use crate::ffi::secret;
use crate::upload::GoOn;

const MARGIN: Duration = Duration::from_secs(60);
const FORM: (&str, &str) = ("Content-Type", "application/x-www-form-urlencoded");
const OK: u32 = 200;

pub struct Account {
    pub client_id: String,
    pub client_secret: Option<String>,
    pub google: String,
    pub open_page: Box<dyn Fn(&str) + Send + Sync>,
    file: PathBuf,
    access: Mutex<Option<Access>>,
}

struct Access {
    authorization: String,
    until: Instant,
}

impl Account {
    pub fn new(
        client_id: &str,
        client_secret: Option<&str>,
        file: PathBuf,
        open_page: impl Fn(&str) + Send + Sync + 'static,
    ) -> Self {
        Self {
            client_id: client_id.to_owned(),
            client_secret: client_secret.map(str::to_owned),
            google: "https://oauth2.googleapis.com".to_owned(),
            open_page: Box::new(open_page),
            file,
            access: Mutex::default(),
        }
    }

    pub fn is_signed_in(&self) -> bool {
        self.file.is_file()
    }

    pub fn sign_out(&self) -> io::Result<()> {
        self.forget_access();
        let refresh_token = self.saved();
        fs::remove_file(&self.file)?;
        if let Some(token) = refresh_token {
            let url = format!("{}/revoke", self.google);
            let revoke = move || match post(&url, &[("token", &token)]) {
                Ok(_) => tracing::info!("signed out of YouTube"),
                Err(error) => tracing::warn!(%error, "can't tell Google to forget the sign-in"),
            };
            thread::Builder::new().name("sign out".to_owned()).spawn(revoke)?;
        }
        Ok(())
    }

    pub fn forget_access(&self) {
        *self.access() = None;
    }

    pub fn authorization(&self, go_on: GoOn) -> Result<String, Error> {
        let valid = |access: &&Access| Instant::now() < access.until;
        if let Some(access) = self.access().as_ref().filter(valid) {
            return Ok(access.authorization.clone());
        }
        let tokens = match self.saved().map(|token| self.refresh(&token)) {
            Some(Err(Error::Refused { refusal: Some(Refusal::SignInExpired), .. })) => {
                self.delete_saved();
                self.sign_in(go_on)?
            }
            None => self.sign_in(go_on)?,
            Some(refreshed) => refreshed?,
        };
        let lifetime = Duration::from_secs(tokens.expires_in).saturating_sub(MARGIN);
        let authorization = ["Bearer", &tokens.access_token].join(" ");
        let until = Instant::now() + lifetime;
        *self.access() = Some(Access { authorization: authorization.clone(), until });
        Ok(authorization)
    }

    fn sign_in(&self, go_on: GoOn) -> Result<Tokens, Error> {
        let tokens = sign_in::ask(self, go_on)?;
        self.save(tokens.refresh_token.as_deref())?;
        Ok(tokens)
    }

    fn delete_saved(&self) {
        if let Err(error) = fs::remove_file(&self.file) {
            tracing::warn!(%error, "can't delete the expired sign-in");
        }
    }

    pub fn ask_for_tokens(&self, fields: &[(&str, &str)]) -> Result<Tokens, Error> {
        let mut fields = fields.to_vec();
        fields.push(("client_id", &self.client_id));
        if let Some(secret) = &self.client_secret {
            fields.push(("client_secret", secret));
        }
        let answer = post(&format!("{}/token", self.google), &fields)?;
        Tokens::from_answer(&answer).ok_or(Error::UnknownAnswer)
    }

    fn refresh(&self, token: &str) -> Result<Tokens, Error> {
        self.ask_for_tokens(&[("grant_type", "refresh_token"), ("refresh_token", token)])
    }

    fn access(&self) -> MutexGuard<'_, Option<Access>> {
        self.access.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn saved(&self) -> Option<String> {
        let protected = fs::read(&self.file).ok()?;
        let token = secret::unprotect(&protected)
            .inspect_err(|error| tracing::warn!(%error, "can't read the saved sign-in"))
            .ok()?;
        String::from_utf8(token).ok()
    }

    fn save(&self, refresh_token: Option<&str>) -> Result<(), Error> {
        let token = refresh_token.ok_or(Error::UnknownAnswer)?;
        let protected = secret::protect(token.as_bytes())?;
        if let Err(error) = fs::write(&self.file, protected) {
            tracing::warn!(%error, "can't save the sign-in");
        }
        Ok(())
    }
}

fn post(url: &str, fields: &[(&str, &str)]) -> Result<Vec<u8>, Error> {
    let body = form(fields);
    let request = Request { method: "POST", url, headers: &[FORM], body: body.as_bytes() };
    let answer = http::send(&request, |_| true)?;
    if answer.status == OK { Ok(answer.body) } else { Err(Error::refused(&answer)) }
}
