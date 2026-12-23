use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::{env, fs};

use super::*;

const INSTALLER: &[u8] = b"not really a program";

fn serve(answers: Vec<(u32, Vec<u8>)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        for (status, body) in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let _request = stream.read(&mut [0; 2048]).unwrap();
            let length = body.len();
            let head = format!("HTTP/1.1 {status} x\r\nContent-Length: {length}\r\n");
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(b"Connection: close\r\n\r\n").unwrap();
            stream.write_all(&body).unwrap();
        }
    });
    address
}

fn release(version: &str, installer: &[u8]) -> Vec<u8> {
    let mut digest = String::new();
    for byte in hash::sha256(installer).unwrap() {
        write!(digest, "{byte:02x}").unwrap();
    }
    let name = format!("rewind-{version}-installer.exe");
    let assets = format!(r#"[{{"name": "{name}", "digest": "sha256:{digest}"}}]"#);
    format!(r#"{{"tag_name": "v{version}", "assets": {assets}}}"#).into_bytes()
}

fn updater(name: &str, answers: Vec<(u32, Vec<u8>)>) -> (Updater, PathBuf) {
    let folder = env::temp_dir().join(format!("rewind-{name}-{}", std::process::id()));
    let address = serve(answers);
    let updater = Updater {
        shared: Arc::new(Shared::new(true, || {})),
        installer: Installer::new(&folder, &folder),
        latest: format!("{address}/latest"),
        downloads: format!("{address}/download"),
        current: Version::parse("0.3.0").unwrap(),
    };
    (updater, folder)
}

fn available(updater: &Updater) -> Release {
    match updater.check().unwrap() {
        State::Available(release) => release,
        state => panic!("{state:?}"),
    }
}

#[test]
fn only_a_newer_release_is_an_update() {
    let answers = ["0.2.9", "0.3.0", "0.3.1"].map(|version| (200, release(version, INSTALLER)));
    let (updater, _) = updater("update-newer", answers.into());
    assert_eq!(updater.check().unwrap(), State::Newest);
    assert_eq!(updater.check().unwrap(), State::Newest);
    assert_eq!(available(&updater).version.to_string(), "0.3.1");
}

#[test]
fn without_any_release_this_one_is_the_newest() {
    let (updater, _) = updater("update-none", vec![(404, b"{}".to_vec())]);
    assert_eq!(updater.check().unwrap(), State::Newest);
}

#[test]
fn a_failed_check_in_the_background_shows_nothing() {
    let (updater, _) = updater("update-quiet", vec![(403, Vec::new()), (200, b"<html>".to_vec())]);
    updater.check_if_wanted();
    updater.check_if_wanted();
    assert_eq!(*updater.shared.state(), State::Unknown);
}

#[test]
fn downloads_the_installer() {
    let answers = vec![(200, release("0.4.0", INSTALLER)), (200, INSTALLER.to_vec())];
    let (updater, folder) = updater("update-download", answers);
    let file = updater.download(&available(&updater)).unwrap();
    assert_eq!(file.file_name().unwrap(), "rewind-0.4.0-installer.exe");
    assert_eq!(fs::read(file).unwrap(), INSTALLER);
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_changed_installer_is_never_saved() {
    let answers = vec![(200, release("0.4.0", INSTALLER)), (200, b"something else".to_vec())];
    let (updater, folder) = updater("update-damaged", answers);
    assert!(matches!(updater.download(&available(&updater)), Err(Error::Damaged)));
    assert!(!folder.exists());
}

#[test]
fn a_cancelled_download_leaves_the_update_available() {
    let answers = vec![(200, release("0.4.0", INSTALLER)), (200, INSTALLER.to_vec())];
    let (updater, folder) = updater("update-cancelled", answers);
    let release = available(&updater);
    updater.shared.is_automatic.store(false, Ordering::Relaxed);
    updater.shared.is_cancelled.store(true, Ordering::Relaxed);
    let (commands, received) = unbounded();
    commands.send(Command::Update { release: release.clone(), is_recording: false }).unwrap();
    drop(commands);
    updater.run(&received);
    assert_eq!(*updater.shared.state(), State::Available(release));
    assert!(!folder.exists());
}
