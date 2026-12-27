use std::fmt::Write as _;

use serde::Deserialize;
use serde_json::json;

const AUTHORIZE: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const SCOPE: &str = "https://www.googleapis.com/auth/youtube";
const LONGEST_TITLE: usize = 100;
const NOT_THERE: [&str; 3] = ["deleted", "failed", "rejected"];
const NOT_IN_TITLES: [char; 2] = ['<', '>'];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleProblem {
    Empty,
    TooLong { longest: usize },
    AngleBrackets,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub expires_in: u64,
    pub refresh_token: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    SignInExpired,
    NoChannel,
    AppLimit,
    ChannelLimit,
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Consent {
    Given { code: String },
    Refused { error: String },
}

pub struct ConsentRequest<'a> {
    pub client_id: &'a str,
    pub redirect: &'a str,
    pub verifier_sha256: &'a [u8],
    pub state: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playlist {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaylistPage {
    pub playlists: Vec<Playlist>,
    pub next: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlaylistAnswer {
    #[serde(default)]
    items: Vec<PlaylistItem>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct PlaylistItem {
    id: String,
    snippet: PlaylistSnippet,
}

#[derive(Deserialize)]
struct PlaylistSnippet {
    title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostedVideo {
    pub id: String,
    pub title: String,
    pub bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryPage {
    pub videos: Vec<String>,
    pub next: Option<String>,
}

#[derive(Deserialize)]
struct Items<T> {
    #[serde(default = "Vec::new")]
    items: Vec<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelItem {
    content_details: ChannelDetails,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelDetails {
    related_playlists: RelatedPlaylists,
}

#[derive(Deserialize)]
struct RelatedPlaylists {
    uploads: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryAnswer {
    #[serde(default)]
    items: Vec<EntryItem>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryItem {
    content_details: EntryDetails,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryDetails {
    video_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VideoItem {
    id: String,
    snippet: VideoSnippet,
    status: VideoStatus,
    file_details: Option<FileDetails>,
}

#[derive(Deserialize)]
struct VideoSnippet {
    title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VideoStatus {
    upload_status: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileDetails {
    file_size: Option<String>,
}

#[derive(Deserialize)]
struct Video {
    id: String,
}

#[derive(Deserialize)]
struct ApiAnswer {
    error: ApiError,
}

#[derive(Deserialize)]
struct ApiError {
    message: String,
    #[serde(default)]
    errors: Vec<ApiReason>,
}

#[derive(Deserialize)]
struct ApiReason {
    reason: String,
}

#[derive(Deserialize)]
struct SignInError {
    error: String,
    error_description: Option<String>,
}

pub fn title_problem(title: &str) -> Option<TitleProblem> {
    if title.trim().is_empty() {
        Some(TitleProblem::Empty)
    } else if title.contains(NOT_IN_TITLES) {
        Some(TitleProblem::AngleBrackets)
    } else if title.trim().chars().count() > LONGEST_TITLE {
        Some(TitleProblem::TooLong { longest: LONGEST_TITLE })
    } else {
        None
    }
}

pub fn video(title: &str, privacy: &str) -> Vec<u8> {
    json!({ "snippet": { "title": title.trim() }, "status": { "privacyStatus": privacy } })
        .to_string()
        .into_bytes()
}

pub fn video_id(answer: &[u8]) -> Option<String> {
    serde_json::from_slice(answer).ok().map(|Video { id }| id)
}

pub fn uploads_playlist(answer: &[u8]) -> Option<Option<String>> {
    let Items::<ChannelItem> { items } = serde_json::from_slice(answer).ok()?;
    Some(items.into_iter().next().map(|item| item.content_details.related_playlists.uploads))
}

pub fn posted_videos(answer: &[u8]) -> Option<Vec<PostedVideo>> {
    let Items::<VideoItem> { items } = serde_json::from_slice(answer).ok()?;
    let is_there = |video: &VideoItem| !NOT_THERE.contains(&&*video.status.upload_status);
    let posted = items.into_iter().filter(is_there).map(|video| PostedVideo {
        id: video.id,
        title: video.snippet.title,
        bytes: video.file_details.and_then(|file| file.file_size?.parse().ok()),
    });
    Some(posted.collect())
}

pub fn playlist_entry(playlist_id: &str, video_id: &str) -> Vec<u8> {
    let video = json!({ "kind": "youtube#video", "videoId": video_id });
    json!({ "snippet": { "playlistId": playlist_id, "resourceId": video } })
        .to_string()
        .into_bytes()
}

pub fn received(range: Option<&str>) -> Option<u64> {
    let Some(range) = range else { return Some(0) };
    let last: u64 = range.trim().strip_prefix("bytes=0-")?.parse().ok()?;
    last.checked_add(1)
}

impl Tokens {
    pub fn from_answer(answer: &[u8]) -> Option<Self> {
        serde_json::from_slice(answer).ok()
    }
}

impl PlaylistPage {
    pub fn from_answer(answer: &[u8]) -> Option<Self> {
        let PlaylistAnswer { items, next_page_token } = serde_json::from_slice(answer).ok()?;
        let playlists = items
            .into_iter()
            .map(|PlaylistItem { id, snippet }| Playlist { id, title: snippet.title })
            .collect();
        Some(Self { playlists, next: next_page_token })
    }
}

impl EntryPage {
    pub fn from_answer(answer: &[u8]) -> Option<Self> {
        let EntryAnswer { items, next_page_token } = serde_json::from_slice(answer).ok()?;
        let videos = items.into_iter().map(|item| item.content_details.video_id).collect();
        Some(Self { videos, next: next_page_token })
    }
}

impl Refusal {
    pub fn from_answer(answer: &[u8]) -> Option<Self> {
        if let Ok(SignInError { error, error_description }) = serde_json::from_slice(answer) {
            return Some(match &*error {
                "invalid_grant" => Self::SignInExpired,
                _ => Self::Other(error_description.unwrap_or(error)),
            });
        }
        let ApiAnswer { error } = serde_json::from_slice(answer).ok()?;
        let reason = error.errors.first().map_or("", |first| &*first.reason);
        Some(match reason {
            "youtubeSignupRequired" => Self::NoChannel,
            "quotaExceeded" | "dailyLimitExceeded" => Self::AppLimit,
            "uploadLimitExceeded" => Self::ChannelLimit,
            _ => Self::Other(error.message),
        })
    }
}

impl ConsentRequest<'_> {
    pub fn url(&self) -> String {
        let query = form(&[
            ("client_id", self.client_id),
            ("redirect_uri", self.redirect),
            ("response_type", "code"),
            ("scope", SCOPE),
            ("code_challenge", &base64url(self.verifier_sha256)),
            ("code_challenge_method", "S256"),
            ("state", self.state),
            ("access_type", "offline"),
            ("prompt", "consent"),
        ]);
        format!("{AUTHORIZE}?{query}")
    }
}

impl Consent {
    pub fn from_request(request: &str, state: &str) -> Option<Self> {
        let target = request.strip_prefix("GET /?")?.split(' ').next()?;
        let value = |name: &str| {
            let mut pairs = target.split('&').filter_map(|pair| pair.split_once('='));
            pairs.find(|(given, _)| *given == name).and_then(|(_, value)| decoded(value))
        };
        if value("state")? != state {
            return None;
        }
        match (value("code"), value("error")) {
            (Some(code), None) => Some(Self::Given { code }),
            (_, Some(error)) => Some(Self::Refused { error }),
            (None, None) => None,
        }
    }
}

pub fn form(fields: &[(&str, &str)]) -> String {
    let fields = fields.iter().map(|(name, value)| format!("{name}={}", encoded(value)));
    fields.collect::<Vec<_>>().join("&")
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _never_fails = write!(text, "{byte:02x}");
        text
    })
}

fn encoded(text: &str) -> String {
    text.bytes().fold(String::new(), |mut encoded, byte| {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let _never_fails = write!(encoded, "%{byte:02X}");
        }
        encoded
    })
}

fn decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        rest = after;
        if first != b'%' {
            bytes.push(first);
            continue;
        }
        let (digits, after) = rest.split_at_checked(2)?;
        bytes.push(u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?);
        rest = after;
    }
    String::from_utf8(bytes).ok()
}

fn base64url(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let bits = (0..3).fold(0, |bits, at| {
            bits << 8 | usize::from(group.get(at).copied().unwrap_or_default())
        });
        for letter in 0..=group.len() {
            text.push(char::from(LETTERS[bits >> (18 - 6 * letter) & 63]));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_a_title_as_youtube_does() {
        assert_eq!(title_problem("PoE 2, 23 December"), None);
        assert_eq!(title_problem(&"é".repeat(100)), None);
        assert_eq!(title_problem(" "), Some(TitleProblem::Empty));
        assert_eq!(title_problem("a > b"), Some(TitleProblem::AngleBrackets));
        assert_eq!(title_problem(&"é".repeat(101)), Some(TitleProblem::TooLong { longest: 100 }));
    }

    #[test]
    fn a_title_with_quotes_stays_valid_json() {
        let text = String::from_utf8(video(" the \"best\" \\ clip ", "unlisted")).unwrap();
        let read: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(read["snippet"]["title"], "the \"best\" \\ clip");
        assert_eq!(read["status"]["privacyStatus"], "unlisted");
    }

    #[test]
    fn reads_how_much_of_an_upload_arrived() {
        assert_eq!(received(None), Some(0));
        assert_eq!(received(Some("bytes=0-524287")), Some(524_288));
        for wrong in ["", "bytes=5-9", "bytes=0-", "bytes=0-18446744073709551615"] {
            assert_eq!(received(Some(wrong)), None, "{wrong}");
        }
    }

    #[test]
    fn reads_what_google_answers() {
        assert_eq!(video_id(br#"{"kind": "youtube#video", "id": "abc_-1"}"#).unwrap(), "abc_-1");
        assert_eq!(video_id(b"<html>"), None);
        let tokens = br#"{"access_token": "a", "expires_in": 3599, "token_type": "Bearer"}"#;
        let expected =
            Tokens { access_token: "a".to_owned(), expires_in: 3599, refresh_token: None };
        assert_eq!(Tokens::from_answer(tokens), Some(expected));
    }

    #[test]
    fn reads_a_page_of_playlists() {
        let answer = br#"{"nextPageToken": "n", "pageInfo": {"totalResults": 60},
            "items": [{"id": "PL1", "snippet": {"title": "Combos", "channelId": "c"}}]}"#;
        let combos = Playlist { id: "PL1".to_owned(), title: "Combos".to_owned() };
        let page = PlaylistPage { playlists: vec![combos], next: Some("n".to_owned()) };
        assert_eq!(PlaylistPage::from_answer(answer), Some(page));
        let none = PlaylistPage { playlists: Vec::new(), next: None };
        assert_eq!(PlaylistPage::from_answer(br#"{"items": []}"#), Some(none));
        assert_eq!(PlaylistPage::from_answer(b"<html>"), None);
    }

    #[test]
    fn reads_the_videos_of_a_channel() {
        let channel = br#"{"items": [{"contentDetails": {"relatedPlaylists": {"likes": "LL",
            "uploads": "UU1"}}}]}"#;
        assert_eq!(uploads_playlist(channel), Some(Some("UU1".to_owned())));
        assert_eq!(uploads_playlist(br#"{"pageInfo": {"totalResults": 0}}"#), Some(None));
        assert_eq!(uploads_playlist(b"<html>"), None);
        let entries = br#"{"nextPageToken": "n", "items": [{"contentDetails": {"videoId": "a",
            "videoPublishedAt": "2026-12-27T11:00:00Z"}}]}"#;
        let page = EntryPage { videos: vec!["a".to_owned()], next: Some("n".to_owned()) };
        assert_eq!(EntryPage::from_answer(entries), Some(page));
        assert_eq!(EntryPage::from_answer(b"<html>"), None);
    }

    #[test]
    fn a_video_that_youtube_dropped_is_not_there() {
        let video = |id: &str, status: &str, file: serde_json::Value| {
            json!({ "id": id, "snippet": { "title": id }, "status": { "uploadStatus": status },
                "fileDetails": file })
        };
        let answer = json!({ "items": [
            video("a", "processed", json!({ "fileName": "unknown", "fileSize": "5000000000" })),
            video("b", "uploaded", json!(null)),
            video("c", "failed", json!({ "fileSize": "1" })),
            video("d", "rejected", json!({ "fileSize": "2" })),
        ] });
        let posted =
            |id: &str, bytes| PostedVideo { id: id.to_owned(), title: id.to_owned(), bytes };
        assert_eq!(
            posted_videos(answer.to_string().as_bytes()),
            Some(vec![posted("a", Some(5_000_000_000)), posted("b", None)])
        );
        assert_eq!(posted_videos(b"<html>"), None);
    }

    #[test]
    fn tells_refusals_apart() {
        let api = |reason: &str| {
            let error = json!({ "code": 403, "message": "No.", "errors": [{ "reason": reason }] });
            Refusal::from_answer(json!({ "error": error }).to_string().as_bytes())
        };
        assert_eq!(api("youtubeSignupRequired"), Some(Refusal::NoChannel));
        assert_eq!(api("quotaExceeded"), Some(Refusal::AppLimit));
        assert_eq!(api("uploadLimitExceeded"), Some(Refusal::ChannelLimit));
        assert_eq!(api("forbidden"), Some(Refusal::Other("No.".to_owned())));
        let expired = br#"{"error": "invalid_grant", "error_description": "Bad Request"}"#;
        assert_eq!(Refusal::from_answer(expired), Some(Refusal::SignInExpired));
        let missing = br#"{"error": "invalid_request", "error_description": "No secret."}"#;
        assert_eq!(Refusal::from_answer(missing), Some(Refusal::Other("No secret.".to_owned())));
        assert_eq!(Refusal::from_answer(b"<html>"), None);
    }

    #[test]
    fn the_challenge_matches_the_example_in_rfc_7636() {
        let sha256 = [
            19, 211, 30, 150, 26, 26, 216, 236, 47, 22, 177, 12, 76, 152, 46, 8, 118, 168, 120,
            173, 109, 241, 68, 86, 110, 225, 137, 74, 203, 112, 249, 195,
        ];
        assert_eq!(base64url(&sha256), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(base64url(b"ab"), "YWI");
    }

    #[test]
    fn asks_for_consent_with_everything_encoded() {
        let request = ConsentRequest {
            client_id: "1-a.apps.googleusercontent.com",
            redirect: "http://127.0.0.1:5000",
            verifier_sha256: b"abc",
            state: "s",
        };
        let url = request.url();
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A5000&"), "{url}");
        assert!(url.contains("code_challenge=YWJj&code_challenge_method=S256&state=s&"), "{url}");
    }

    #[test]
    fn only_an_answer_with_the_right_state_counts() {
        let read = |target: &str| Consent::from_request(&format!("GET {target} HTTP/1.1"), "s1");
        let given = Consent::Given { code: "4/0a b".to_owned() };
        assert_eq!(read("/?state=s1&code=4%2F0a%20b&scope=x"), Some(given));
        let refused = Consent::Refused { error: "access_denied".to_owned() };
        assert_eq!(read("/?error=access_denied&state=s1"), Some(refused));
        for wrong in ["/favicon.ico", "/?code=a", "/?state=s2&code=a", "/?state=s1", "/?state=%"] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
    }
}
