use std::fmt;

use serde::Deserialize;

const HASH_PREFIX: &str = "sha256:";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub installer_sha256: [u8; 32],
}

#[derive(Deserialize)]
struct Answer {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    digest: Option<String>,
}

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| part.parse().ok());
        let version = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Self(version))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

impl Release {
    pub fn from_github(answer: &[u8]) -> Option<Self> {
        let Answer { tag_name, assets } = serde_json::from_slice(answer).ok()?;
        let version = Version::parse(tag_name.strip_prefix('v')?)?;
        let name = installer_name(version);
        let installer = assets.into_iter().find(|asset| asset.name == name)?;
        let installer_sha256 = bytes_from_hex(installer.digest?.strip_prefix(HASH_PREFIX)?)?;
        Some(Self { version, installer_sha256 })
    }

    pub fn installer_name(&self) -> String {
        installer_name(self.version)
    }

    pub fn tag(&self) -> String {
        format!("v{}", self.version)
    }
}

fn installer_name(version: Version) -> String {
    format!("rewind-{version}-installer.exe")
}

fn bytes_from_hex(text: &str) -> Option<[u8; 32]> {
    let mut bytes = [0; 32];
    if text.len() != 2 * bytes.len() || !text.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * index..2 * index + 2], 16).ok()?;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(tag: &str, name: &str, digest: &str) -> String {
        format!(
            r#"{{"tag_name": "{tag}", "draft": false, "assets": [
                {{"name": "notes.txt", "digest": null}},
                {{"name": "{name}", "size": 5, "digest": {digest}}}
            ]}}"#
        )
    }

    #[test]
    fn versions_compare_by_number() {
        let version = |text| Version::parse(text).unwrap();
        assert!(version("0.10.0") > version("0.9.9"));
        assert!(version("1.0.0") > version("0.99.99"));
        assert_eq!(version("0.3.1").to_string(), "0.3.1");
        for wrong in ["", "1", "1.2", "1.2.3.4", "1.2.3-beta", "v1.2.3", "1..3"] {
            assert_eq!(Version::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn finds_the_installer_of_a_release() {
        let digest = format!("\"sha256:{}\"", "0f".repeat(32));
        let name = "rewind-0.3.0-installer.exe";
        let release = Release::from_github(answer("v0.3.0", name, &digest).as_bytes()).unwrap();
        assert_eq!(release.version, Version([0, 3, 0]));
        assert_eq!(release.installer_sha256, [0x0f; 32]);
        assert_eq!(release.installer_name(), name);
    }

    #[test]
    fn a_release_without_a_checkable_installer_is_none() {
        let digest = format!("\"sha256:{}\"", "0f".repeat(32));
        let name = "rewind-0.3.0-installer.exe";
        for (tag, name, digest) in [
            ("0.3.0", name, &*digest),
            ("v0.3.1", name, &digest),
            ("v0.3.0", "rewind-0.3.0-portable.zip", &digest),
            ("v0.3.0", name, "null"),
            ("v0.3.0", name, "\"sha256:0f\""),
            ("v0.3.0", name, "\"md5:0f\""),
        ] {
            let answer = answer(tag, name, digest);
            assert_eq!(Release::from_github(answer.as_bytes()), None, "{answer}");
        }
        assert_eq!(Release::from_github(b"<html>"), None);
    }
}
