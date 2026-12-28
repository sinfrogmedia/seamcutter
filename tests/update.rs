//! Updating, against a small web server on this computer.
use seamcutter::update::*;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;

const PROGRAM: &[u8] = b"MZ the new program";

fn sum(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Serves a release with this tag and checksum, and download addresses that
/// start with `base` or else with the server's own.
fn serve(tag: &str, sha: &str, base: Option<&str>) -> Source {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let own = format!("http://{}/", server.local_addr().unwrap());
    let base = base.unwrap_or(&own);
    let json = format!(
        r#"{{"tag_name":"{tag}","assets":[{{"name":"other.zip"}},{{"name":"{ASSET}","digest":"sha256:{sha}","browser_download_url":"{base}get"}}]}}"#
    );
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let first = lines.next().unwrap().unwrap();
            while lines.next().is_some_and(|l| !l.unwrap().is_empty()) {}
            let (status, body) = match first.split(' ').nth(1).unwrap() {
                "/api" => ("200 OK", json.as_bytes()),
                "/get" => ("200 OK", PROGRAM),
                _ => ("404 Not Found", &b"{}"[..]),
            };
            let size = body.len();
            write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n").unwrap();
            stream.write_all(body).unwrap();
        }
    });
    Source { api: format!("{own}api"), downloads: own.clone(), page: own }
}

fn program(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("seamcutter-update-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("SeamCutter.exe");
    std::fs::write(&path, "the old program").unwrap();
    path
}

#[test]
fn only_newer_versions_are_offered() {
    let source = serve("v0.10.0", &sum(PROGRAM), None);
    assert_eq!(newer(&source, "0.9.3").unwrap().unwrap().version, "0.10.0");
    assert_eq!(newer(&source, "0.10.0").unwrap(), None);
    assert_eq!(newer(&source, "1.0.0").unwrap(), None);
    assert_eq!(newer(&serve("nightly", "", None), "0.1.0").unwrap(), None);
    // Before the first release GitHub has nothing at that address.
    let none = Source { api: source.api.replace("/api", "/none"), ..source };
    assert_eq!(newer(&none, "0.1.0").unwrap(), None);
}

#[test]
fn an_update_takes_the_place_of_the_program() {
    let path = program("good");
    let release = newer(&serve("v2.0.0", &sum(PROGRAM), None), "1.0.0").unwrap().unwrap();
    install(&release, &path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), PROGRAM);
    let old = path.with_file_name("SeamCutter.old.exe");
    assert_eq!(std::fs::read(&old).unwrap(), b"the old program");
    tidy(&path);
    assert!(!old.exists());
    assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn damaged_or_foreign_downloads_change_nothing() {
    let path = program("bad");
    let release = newer(&serve("v2.0.0", &sum(b"else"), None), "1.0.0").unwrap().unwrap();
    assert!(install(&release, &path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"the old program");
    assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    assert!(newer(&serve("v2.0.0", &sum(PROGRAM), Some("https://example.com/")), "1.0.0").is_err());
}
