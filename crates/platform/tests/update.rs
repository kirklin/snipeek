//! Fetches from a server on this Mac, and puts one made-up app in place of another.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use snipeek_platform::update::{can_replace, check, digest, fetch, is_signed, replace, unpack};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let name = format!("snipeek-update-{name}-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Serves a file of some size at `/file`, which `/latest` leads to.
fn serve(size: usize) -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for connection in server.incoming() {
            let mut connection = connection.unwrap();
            let mut lines = BufReader::new(connection.try_clone().unwrap()).lines();
            let first = lines.next().unwrap().unwrap();
            while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
            let (head, body) = match first.split(' ').nth(1).unwrap() {
                "/file" => ("200 OK", vec![7; size]),
                "/latest" => ("302 Found\r\nLocation: /file", Vec::new()),
                _ => ("404 Not Found", b"nothing here".to_vec()),
            };
            let length = body.len();
            let head =
                format!("HTTP/1.1 {head}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
            // Whoever has seen enough hangs up.
            let _ = connection.write_all(head.as_bytes());
            let _ = connection.write_all(&body);
        }
    });
    address
}

#[test]
fn a_file_is_fetched_whole_or_not_at_all() {
    const SIZE: usize = 3_000_000;
    let (folder, address) = (Folder::new("fetch"), serve(SIZE));
    let path = folder.0.join("file");
    let seen = AtomicU64::new(0);
    let progress = |bytes| seen.store(bytes, Ordering::Relaxed);
    fetch(
        &format!("{address}/latest"),
        &path,
        SIZE as u64,
        true,
        progress,
    )
    .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), vec![7; SIZE]);
    assert_eq!(seen.into_inner(), SIZE as u64);
    std::fs::remove_file(&path).unwrap();

    let refuse = |address: &str, most| {
        let error = fetch(address, &path, most, false, |_| {}).unwrap_err();
        assert!(!path.exists());
        error.to_string()
    };
    let missing = refuse(&format!("{address}/other"), 1000);
    assert!(missing.contains("404"), "{missing}");
    let large = refuse(&format!("{address}/file"), 1000);
    assert!(large.contains("larger"), "{large}");
    refuse("http://127.0.0.1:1/file", 1000);
    refuse("", 1000);
}

#[test]
fn a_signature_holds_for_one_text_and_one_key() {
    fn bytes<const COUNT: usize>(hex: &str) -> [u8; COUNT] {
        std::array::from_fn(|at| u8::from_str_radix(&hex[at * 2..at * 2 + 2], 16).unwrap())
    }
    // The third example of RFC 8032.
    let key = bytes("fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025");
    let signature = bytes(
        "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac\
         18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a",
    );
    assert!(is_signed(&[0xaf, 0x82], &signature, &key));
    assert!(!is_signed(&[0xaf, 0x83], &signature, &key));
    assert!(!is_signed(&[], &signature, &key));
    let (mut other_key, mut other) = (key, signature);
    other_key[0] ^= 1;
    other[5] ^= 1;
    assert!(!is_signed(&[0xaf, 0x82], &signature, &other_key));
    assert!(!is_signed(&[0xaf, 0x82], &other, &key));
}

#[test]
fn a_digest_is_that_of_the_file() {
    let folder = Folder::new("digest");
    let path = folder.0.join("abc");
    std::fs::write(&path, "abc").unwrap();
    let hex: String = digest(&path)
        .unwrap()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let known = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(hex, known);
    assert!(digest(&folder.0.join("other")).is_err());
}

const NAME: &str = "com.snipeek.test";

fn run(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
}

/// An app that does nothing, signed like Snipeek.
fn make(folder: &Path, version: &str) -> PathBuf {
    let app = folder.join("Made Up.app");
    std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
        <key>CFBundleExecutable</key><string>made-up</string>
        <key>CFBundleIdentifier</key><string>{NAME}</string>
        <key>CFBundlePackageType</key><string>APPL</string>
        <key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>"#
    );
    std::fs::write(app.join("Contents/Info.plist"), plist).unwrap();
    std::fs::copy("/usr/bin/true", app.join("Contents/MacOS/made-up")).unwrap();
    run(Command::new("codesign")
        .args(["--force", "--sign", "-", "--identifier", NAME])
        .arg(&app));
    app
}

#[test]
fn an_app_is_replaced_by_a_newer_one() {
    let folder = Folder::new("replace");
    let [here, there, unpacked] = ["here", "there", "unpacked"].map(|name| folder.0.join(name));
    let (old, new) = (make(&here, "1.0.0"), make(&there, "1.0.1"));
    std::fs::write(old.join("Contents/left-over"), "").unwrap();
    let package = folder.0.join("package.zip");
    run(Command::new("ditto")
        .args(["-c", "-k", "--keepParent"])
        .args([&new, &package]));
    let new = unpack(&package, &unpacked).unwrap();
    check(&new, NAME, "1.0.1").unwrap();
    assert!(check(&new, NAME, "1.0.2").is_err());
    assert!(check(&new, "com.snipeek.other", "1.0.1").is_err());

    assert!(can_replace(&old));
    replace(&old, &new).unwrap();
    check(&old, NAME, "1.0.1").unwrap();
    assert!(!old.join("Contents/left-over").exists());
    // Nothing is left beside it.
    assert_eq!(std::fs::read_dir(&here).unwrap().count(), 1);

    // An app that was changed on its way is not taken, and one that is missing changes nothing.
    std::fs::write(new.join("Contents/MacOS/made-up"), "changed").unwrap();
    assert!(check(&new, NAME, "1.0.1").is_err());
    assert!(replace(&old, &folder.0.join("nothing.app")).is_err());
    check(&old, NAME, "1.0.1").unwrap();
    assert!(!can_replace(Path::new("/System/Applications/Notes.app")));
}
