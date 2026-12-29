use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{env, fs, thread};

use crossbeam_channel::{Receiver, unbounded};

use super::*;
use crate::upload::Stage;
use transfer::CHUNK;

const TOKENS: &str = r#"{"access_token": "a1", "expires_in": 3599, "refresh_token": "r1"}"#;
const REFRESHED: &str = r#"{"access_token": "a2", "expires_in": 3599}"#;
const VIDEO: &str = r#"{"id": "abc"}"#;

struct Asked {
    head: String,
    body: Vec<u8>,
}

struct Google {
    address: String,
    asked: Receiver<Asked>,
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn read_request(stream: &mut TcpStream) -> Asked {
    let mut request = Vec::new();
    let mut byte = [0];
    while !request.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        request.push(byte[0]);
    }
    let head = String::from_utf8(request).unwrap();
    let length = head.lines().find_map(|line| line.strip_prefix("Content-Length: "));
    let mut body = vec![0; length.map_or(0, |length| length.parse().unwrap())];
    stream.read_exact(&mut body).unwrap();
    Asked { head, body }
}

fn google(answers: Vec<(&'static str, &'static str)>) -> Google {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (sender, asked) = unbounded();
    let own = address.clone();
    thread::spawn(move || {
        for (head, body) in answers {
            let (mut stream, _) = listener.accept().unwrap();
            sender.send(read_request(&mut stream)).unwrap();
            if head.is_empty() {
                continue;
            }
            let head = head.replace("{own}", &own);
            let length = body.len();
            write!(stream, "HTTP/1.1 {head}\r\nContent-Length: {length}\r\n").unwrap();
            write!(stream, "Connection: close\r\n\r\n{body}").unwrap();
        }
    });
    Google { address, asked }
}

fn visit(url: &str, answer: &str) {
    let value = |name: &str| {
        let (_, after) = url.split_once(&format!("{name}=")).unwrap();
        after.split('&').next().unwrap().to_owned()
    };
    let redirect = value("redirect_uri").replace("%3A", ":").replace("%2F", "/");
    let (state, address) = (value("state"), redirect.strip_prefix("http://").unwrap().to_owned());
    let answer = answer.to_owned();
    thread::spawn(move || {
        for (target, status) in [
            ("/favicon.ico".to_owned(), "404"),
            (format!("/?code=wrong&state=0{state}"), "404"),
            (format!("/?state={state}&{answer}"), "200"),
        ] {
            let mut stream = TcpStream::connect(&address).unwrap();
            write!(stream, "GET {target} HTTP/1.1\r\nHost: {address}\r\n\r\n").unwrap();
            let mut page = String::new();
            stream.read_to_string(&mut page).unwrap();
            assert!(page.starts_with(&format!("HTTP/1.0 {status} ")), "{page}");
        }
    });
}

fn youtube(name: &str, google: &Google, answer: &'static str) -> (Youtube, Upload, Folder) {
    let folder = env::temp_dir().join(format!("rewind-youtube-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let clip = folder.join("clip.mp4");
    fs::write(&clip, vec![7; CHUNK as usize + 10]).unwrap();
    let file = folder.join(TOKEN_FILE);
    let mut account = Account::new("id", Some("shh"), file, move |url| visit(url, answer));
    account.google = google.address.clone();
    let videos = format!("{}/videos", google.address);
    let api = google.address.clone();
    let youtube = Youtube { account, videos, api, first_pause: Duration::ZERO };
    let upload = Upload {
        clip,
        bytes: CHUNK + 10,
        title: "A clip".to_owned(),
        visibility: Visibility::Unlisted,
        playlist: None,
    };
    (youtube, upload, Folder(folder))
}

fn uploaded(playlist_error: Option<&str>) -> Uploaded {
    let playlist_error = playlist_error.map(str::to_owned);
    Uploaded { url: "https://youtu.be/abc".to_owned(), playlist_error }
}

fn combos() -> Playlist {
    Playlist { id: "PL1".to_owned(), title: "Combos".to_owned() }
}

const SESSION: (&str, &str) = ("200 OK\r\nLocation: {own}/session", "");
const FIRST_PART: (&str, &str) = ("308 Resume Incomplete\r\nRange: bytes=0-8388607", "");
const GIVEN: &str = "code=c%2F1";

fn header<'a>(asked: &'a Asked, name: &str) -> &'a str {
    let lines = &mut asked.head.lines();
    lines.find_map(|line| line.strip_prefix(&format!("{name}: "))).unwrap()
}

#[test]
fn the_agreement_names_every_document_it_links() {
    let google = google(Vec::new());
    let (youtube, _, _folder) = youtube("agreement", &google, "");
    let agreement = youtube.agreement();
    for document in youtube.documents() {
        assert!(agreement.contains(document.name), "{} isn't in: {agreement}", document.name);
    }
}

#[test]
fn signs_in_once_and_sends_a_clip_in_parts() {
    let google = google(vec![
        ("200 OK", TOKENS),
        SESSION,
        FIRST_PART,
        ("201 Created", VIDEO),
        SESSION,
        FIRST_PART,
        ("201 Created", VIDEO),
    ]);
    let (youtube, upload, _folder) = youtube("sign-in", &google, GIVEN);
    assert!(!youtube.is_signed_in());
    assert_eq!(youtube.upload(&upload, &|_| true).unwrap(), uploaded(None));
    assert!(youtube.is_signed_in());

    let tokens = google.asked.recv().unwrap();
    let form = String::from_utf8(tokens.body).unwrap();
    assert!(tokens.head.starts_with("POST /token "), "{}", tokens.head);
    assert!(form.contains("code=c%2F1&code_verifier="), "{form}");
    assert!(form.ends_with("&client_id=id&client_secret=shh"), "{form}");
    let session = google.asked.recv().unwrap();
    assert_eq!(header(&session, "Authorization"), "Bearer a1");
    assert_eq!(header(&session, "X-Upload-Content-Length"), "8388618");
    assert!(String::from_utf8(session.body).unwrap().contains(r#""privacyStatus":"unlisted""#));
    let first = google.asked.recv().unwrap();
    assert!(first.head.starts_with("PUT /session "), "{}", first.head);
    assert_eq!(header(&first, "Content-Range"), "bytes 0-8388607/8388618");
    let last = google.asked.recv().unwrap();
    assert_eq!(header(&last, "Content-Range"), "bytes 8388608-8388617/8388618");
    assert_eq!(last.body, [7; 10]);

    youtube.upload(&upload, &|stage| stage != Stage::SigningIn).unwrap();
}

#[test]
fn goes_on_where_an_interrupted_upload_stopped() {
    let google = google(vec![
        ("200 OK", TOKENS),
        SESSION,
        ("", ""),
        ("308 Resume Incomplete\r\nRange: bytes=0-99", ""),
        ("503 Service Unavailable", ""),
        ("401 Unauthorized", ""),
        ("200 OK", REFRESHED),
        ("308 Resume Incomplete\r\nRange: bytes=0-8388607", ""),
        ("", ""),
        ("201 Created", VIDEO),
    ]);
    let (youtube, upload, _folder) = youtube("interrupted", &google, GIVEN);
    assert_eq!(youtube.upload(&upload, &|_| true).unwrap(), uploaded(None));
    let asked: Vec<Asked> = google.asked.iter().collect();
    let ranges: Vec<&str> =
        [2, 3, 4, 5, 7, 8, 9].map(|at| header(&asked[at], "Content-Range")).into();
    assert_eq!(
        ranges,
        [
            "bytes 0-8388607/8388618",
            "bytes */8388618",
            "bytes 100-8388617/8388618",
            "bytes */8388618",
            "bytes */8388618",
            "bytes 8388608-8388617/8388618",
            "bytes */8388618",
        ]
    );
    assert_eq!(header(&asked[7], "Authorization"), "Bearer a2");
}

#[test]
fn an_expired_sign_in_asks_again() {
    let google = google(vec![
        ("400 Bad Request", r#"{"error": "invalid_grant"}"#),
        ("200 OK", TOKENS),
        SESSION,
        ("201 Created", VIDEO),
    ]);
    let (youtube, upload, _folder) = youtube("expired", &google, GIVEN);
    fs::write(youtube_token(&upload), crate::ffi::secret::protect(b"r0").unwrap()).unwrap();
    let asked = AtomicUsize::new(0);
    let count = |stage| {
        asked.fetch_add(usize::from(stage == Stage::SigningIn), Ordering::Relaxed);
        true
    };
    youtube.upload(&upload, &count).unwrap();
    assert_ne!(asked.load(Ordering::Relaxed), 0);
}

fn youtube_token(upload: &Upload) -> PathBuf {
    upload.clip.with_file_name(TOKEN_FILE)
}

#[test]
fn says_what_youtube_refused() {
    let limit = r#"{"error": {"message": "No.", "errors": [{"reason": "quotaExceeded"}]}}"#;
    let other = r#"{"error": {"message": "No.", "errors": [{"reason": "forbidden"}]}}"#;
    let google =
        google(vec![("200 OK", TOKENS), ("403 Forbidden", limit), ("403 Forbidden", other)]);
    let (youtube, upload, _folder) = youtube("refused", &google, GIVEN);
    let error = youtube.upload(&upload, &|_| true).unwrap_err().to_string();
    assert_eq!(error, message!("youtube.appLimit"));
    let error = youtube.upload(&upload, &|_| true).unwrap_err().to_string();
    assert_eq!(error, "HTTP 403, No.");
}

#[test]
fn gives_up_when_youtube_keeps_failing() {
    let mut answers = vec![("200 OK", TOKENS), SESSION];
    answers.extend([("503 Service Unavailable", ""); 9]);
    let google = google(answers);
    let (youtube, upload, _folder) = youtube("failing", &google, GIVEN);
    let error = youtube.upload(&upload, &|_| true).unwrap_err().to_string();
    assert_eq!(error, "HTTP 503");
    assert_eq!(google.asked.iter().count(), 11);
}

#[test]
fn a_declined_or_cancelled_sign_in_saves_nothing() {
    let google = google(Vec::new());
    let (youtube, upload, _folder) = youtube("declined", &google, "error=access_denied");
    let declined = youtube.upload(&upload, &|_| true).unwrap_err();
    assert!(declined.to_string().contains("access_denied"), "{declined}");
    let cancelled = youtube.upload(&upload, &|_| false).unwrap_err();
    assert!(matches!(cancelled, upload::Error::Stopped), "{cancelled}");
    assert!(!youtube.is_signed_in());
}

#[test]
fn signing_out_revokes_and_forgets_the_sign_in() {
    let google = google(vec![("200 OK", "{}")]);
    let (youtube, upload, _folder) = youtube("sign-out", &google, GIVEN);
    let token = youtube_token(&upload);
    fs::write(&token, crate::ffi::secret::protect(b"r1").unwrap()).unwrap();
    assert!(youtube.is_signed_in());
    youtube.sign_out().unwrap();
    assert!(!youtube.is_signed_in());
    let revoked = google.asked.recv().unwrap();
    assert!(revoked.head.starts_with("POST /revoke "), "{}", revoked.head);
    assert_eq!(revoked.body, b"token=r1");
}

#[test]
fn lists_every_page_of_playlists() {
    let first =
        r#"{"items": [{"id": "PL1", "snippet": {"title": "Combos"}}], "nextPageToken": "a b"}"#;
    let last = r#"{"items": [{"id": "PL2", "snippet": {"title": "Bosses"}}]}"#;
    let google = google(vec![("200 OK", TOKENS), ("200 OK", first), ("200 OK", last)]);
    let (youtube, _, _folder) = youtube("playlists", &google, GIVEN);
    let bosses = Playlist { id: "PL2".to_owned(), title: "Bosses".to_owned() };
    assert_eq!(youtube.playlists(&|_| true).unwrap(), [combos(), bosses]);
    let asked: Vec<Asked> = google.asked.iter().collect();
    let query = "GET /playlists?part=snippet&mine=true&maxResults=50";
    assert!(asked[1].head.starts_with(&format!("{query} ")), "{}", asked[1].head);
    assert!(asked[2].head.starts_with(&format!("{query}&pageToken=a%20b ")), "{}", asked[2].head);
}

#[test]
fn listing_with_an_ended_sign_in_opens_no_browser_unasked() {
    let google = google(vec![("400 Bad Request", r#"{"error": "invalid_grant"}"#)]);
    let (youtube, upload, _folder) = youtube("quiet", &google, GIVEN);
    fs::write(youtube_token(&upload), crate::ffi::secret::protect(b"r0").unwrap()).unwrap();
    let error = youtube.playlists(&|stage| stage != Stage::SigningIn).unwrap_err();
    assert!(matches!(error, upload::Error::Stopped), "{error}");
    assert!(!youtube.is_signed_in());
}

#[test]
fn adds_an_uploaded_clip_to_a_playlist() {
    let conflict = r#"{"error": {"message": "Later.", "errors": []}}"#;
    let google = google(vec![
        ("200 OK", TOKENS),
        SESSION,
        ("201 Created", VIDEO),
        ("409 Conflict", conflict),
        ("200 OK", "{}"),
    ]);
    let (youtube, mut upload, _folder) = youtube("added", &google, GIVEN);
    upload.playlist = Some(combos());
    assert_eq!(youtube.upload(&upload, &|_| true).unwrap(), uploaded(None));
    let asked: Vec<Asked> = google.asked.iter().collect();
    assert!(asked[4].head.starts_with("POST /playlistItems?part=snippet "), "{}", asked[4].head);
    let body = String::from_utf8(asked[4].body.clone()).unwrap();
    assert!(
        body.contains(r#""playlistId":"PL1""#) && body.contains(r#""videoId":"abc""#),
        "{body}"
    );
}

#[test]
fn a_clip_that_misses_its_playlist_is_still_uploaded() {
    let gone = r#"{"error": {"message": "Gone.", "errors": [{"reason": "playlistNotFound"}]}}"#;
    let google =
        google(vec![("200 OK", TOKENS), SESSION, ("201 Created", VIDEO), ("404 Not Found", gone)]);
    let (youtube, mut upload, _folder) = youtube("missed", &google, GIVEN);
    upload.playlist = Some(combos());
    assert_eq!(youtube.upload(&upload, &|_| true).unwrap(), uploaded(Some("HTTP 404, Gone.")));
}

const CHANNEL: &str =
    r#"{"items": [{"contentDetails": {"relatedPlaylists": {"uploads": "UU1"}}}]}"#;

#[test]
fn lists_what_the_channel_has() {
    let first = r#"{"items": [{"contentDetails": {"videoId": "a"}},
        {"contentDetails": {"videoId": "b"}}], "nextPageToken": "n"}"#;
    let videos = r#"{"items": [
        {"id": "a", "snippet": {"title": "A"}, "status": {"uploadStatus": "processed"},
            "fileDetails": {"fileSize": "8388618"}},
        {"id": "b", "snippet": {"title": "B"}, "status": {"uploadStatus": "uploaded"}}]}"#;
    let google = google(vec![
        ("200 OK", TOKENS),
        ("200 OK", CHANNEL),
        ("200 OK", first),
        ("200 OK", videos),
        ("200 OK", r#"{"items": []}"#),
    ]);
    let (youtube, _, _folder) = youtube("posted", &google, GIVEN);
    let posted = |url: &str, title: &str, bytes| Posted {
        url: url.to_owned(),
        title: title.to_owned(),
        bytes,
    };
    assert_eq!(
        youtube.posted(&|_| true).unwrap(),
        [
            posted("https://youtu.be/a", "A", Some(8_388_618)),
            posted("https://youtu.be/b", "B", None)
        ]
    );
    let asked: Vec<String> = google.asked.iter().map(|asked| asked.head).collect();
    for (asked, path) in asked[1..].iter().zip([
        "channels?part=contentDetails&mine=true",
        "playlistItems?part=contentDetails&playlistId=UU1&maxResults=50",
        "videos?part=snippet%2Cstatus%2CfileDetails&id=a%2Cb",
        "playlistItems?part=contentDetails&playlistId=UU1&maxResults=50&pageToken=n",
    ]) {
        assert!(asked.starts_with(&format!("GET /{path} ")), "{asked}");
    }
}

#[test]
fn a_channel_without_videos_has_nothing() {
    let gone = r#"{"error": {"message": "Gone.", "errors": [{"reason": "playlistNotFound"}]}}"#;
    let google = google(vec![
        ("200 OK", TOKENS),
        ("200 OK", CHANNEL),
        ("404 Not Found", gone),
        ("200 OK", r#"{"pageInfo": {"totalResults": 0}}"#),
    ]);
    let (youtube, _, _folder) = youtube("empty", &google, GIVEN);
    assert_eq!(youtube.posted(&|_| true).unwrap(), []);
    assert_eq!(youtube.posted(&|_| true).unwrap(), []);
}
