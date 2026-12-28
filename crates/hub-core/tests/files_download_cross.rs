//! `GET /api/files/download` (PRD-37 I5) of another machine, through the forward: the file or zip
//! as that machine sends it, who may download, and a download cut off there. The other tests of
//! the route are in hub-files.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{Resp, TestCore, sign_in};

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");

/// Every byte but letters and digits percent-encoded, for a query value.
fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

fn url(path: &Path) -> String {
    format!(
        "/api/files/download?path={}",
        encode(&path.to_string_lossy())
    )
}

/// `home/<name>` holding `bytes`.
fn file(c: &TestCore, name: &str, bytes: &[u8]) -> PathBuf {
    let path = c.home().join(name);
    fs::write(&path, bytes).unwrap();
    path
}

/// More than 1 MiB of every byte value, NUL and bytes that are never UTF-8 included.
fn binary() -> Vec<u8> {
    (0..1024 * 1024 + 4097u32)
        .map(|i| (i.wrapping_mul(31) % 256) as u8)
        .collect()
}

// ---- folders ----

/// Every entry of the zip `bytes`: its name and, for a file, its bytes.
fn unzip(bytes: &[u8]) -> Vec<(String, Option<Vec<u8>>)> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..archive.len())
        .map(|i| {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            if entry.is_dir() {
                (name, None)
            } else {
                let mut out = Vec::new();
                std::io::Read::read_to_end(&mut entry, &mut out).unwrap();
                (name, Some(out))
            }
        })
        .collect()
}

/// What a folder holds, as the zip of it should: paths under it with `/`, folders ending in `/`.
fn on_disk(root: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, Option<Vec<u8>>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if entry.file_type().unwrap().is_dir() {
                out.push((format!("{name}/"), None));
                walk(&entry.path(), &format!("{name}/"), out);
            } else {
                out.push((name, Some(fs::read(entry.path()).unwrap())));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, "", &mut out);
    out.sort();
    out
}

fn sorted(mut v: Vec<(String, Option<Vec<u8>>)>) -> Vec<(String, Option<Vec<u8>>)> {
    v.sort();
    v
}

/// `home/proj` with a bit of everything a folder holds.
fn project(c: &TestCore) -> PathBuf {
    let dir = c.home().join("proj");
    fs::create_dir_all(dir.join("src/deep")).unwrap();
    fs::create_dir_all(dir.join("empty")).unwrap();
    fs::write(dir.join("README.md"), b"# proj\n").unwrap();
    fs::write(dir.join(".env"), b"SECRET=1\n").unwrap();
    fs::write(dir.join("筆記 ü.txt"), "中文".as_bytes()).unwrap();
    fs::write(dir.join("src/main.rs"), b"fn main() {}\n").unwrap();
    fs::write(dir.join("src/deep/data.bin"), binary()).unwrap();
    dir
}

// ---- through another hub ----

mod forwarded {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;

    use common::machines::{connect_route, connect_to, route_to};
    use common::remote::ok_remote;

    use super::*;

    fn via_a(path: &Path) -> String {
        format!(
            "/api/machines/m1/api/files/download?path={}",
            encode(&path.to_string_lossy())
        )
    }

    /// What `b` itself answers a browser that downloads `path`.
    fn straight(b: &TestCore, path: &Path) -> Resp {
        let bearer = b.bearer();
        b.req("GET", &url(path), &[("Authorization", &bearer), VIA], None)
    }

    #[test]
    fn a_remote_file_comes_as_it_is_on_that_disk() {
        let (a, cookie) = core();
        let b = TestCore::start(&[]);
        connect_to(&a, "m1", &b);
        let bytes = binary();
        let path = file(&b, "報告 v2#1.bin", &bytes);
        let r = a.req("GET", &via_a(&path), &[("Cookie", &cookie)], None);
        assert_eq!(r.status, 200, "{}", r.body);
        assert!(r.bytes == bytes, "the body differs from the file");
        let direct = straight(&b, &path);
        assert_eq!(direct.status, 200, "{}", direct.body);
        assert_eq!(
            r.header("content-disposition"),
            direct.header("content-disposition")
        );
        assert_eq!(
            r.header("content-length"),
            Some(bytes.len().to_string().as_str())
        );
        let bearer = a.bearer();
        let r = a.req("GET", &via_a(&path), &[("Authorization", &bearer)], None);
        assert_eq!(
            (r.status, r.code().as_str()),
            (403, "BROWSER_ONLY"),
            "{}",
            r.body
        );
    }

    #[test]
    fn this_cores_token_never_downloads_from_a_remote() {
        let (a, _) = core();
        let remote = ok_remote(&a);
        connect_route(&a, "m1", route_to(remote.port, &remote.token));
        let bearer = a.bearer();
        for auth in [
            vec![("Authorization", bearer.as_str())],
            vec![("Authorization", bearer.as_str()), VIA],
        ] {
            let r = a.req(
                "GET",
                "/api/machines/m1/api/files/download?path=%2Fx",
                &auth,
                None,
            );
            assert_eq!(
                (r.status, r.code().as_str()),
                (403, "BROWSER_ONLY"),
                "{auth:?}: {}",
                r.body
            );
        }
        assert!(remote.seen_at("/api/files/download").is_empty());
    }

    #[test]
    fn a_remote_folder_comes_as_a_zip_of_what_is_on_that_disk() {
        let (a, cookie) = core();
        let b = TestCore::start(&[]);
        connect_to(&a, "m1", &b);
        let dir = project(&b);
        let r = a.req("GET", &via_a(&dir), &[("Cookie", &cookie)], None);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.header("content-type"), Some("application/zip"));
        assert_eq!(
            r.header("content-disposition"),
            Some("attachment; filename*=UTF-8''proj.zip")
        );
        assert_eq!(sorted(unzip(&r.bytes)), on_disk(&dir));
    }

    /// A remote that answers a download with `partial` and closes the connection, and every
    /// other request (the relay's) `404`; its port.
    fn cut_off_remote(partial: &'static [u8]) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let head = read_head(&mut stream);
                let answer: &[u8] = if head.starts_with("GET /api/files/download") {
                    partial
                } else {
                    // Said, not only done: the core would keep the connection for its next request,
                    // the download, and find it closed.
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                };
                let _ = stream.write_all(answer);
                // Dropping the stream closes the connection mid-answer.
            }
        });
        port
    }

    /// Reads up to the blank line that ends a request's headers.
    fn read_head(stream: &mut TcpStream) -> String {
        let mut head = Vec::new();
        let mut byte = [0u8];
        while !head.ends_with(b"\r\n\r\n") {
            match stream.read(&mut byte) {
                Ok(1) => head.push(byte[0]),
                _ => break,
            }
        }
        String::from_utf8_lossy(&head).into_owned()
    }

    /// A browser's download through `a` from machine `m1`: its head and the body bytes exactly
    /// as they came, read until `a` closes the connection.
    fn download_raw(a: &TestCore, cookie: &str) -> (String, Vec<u8>) {
        let mut s = TcpStream::connect(("127.0.0.1", a.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let request = format!(
            "GET /api/machines/m1/api/files/download?path=%2Fx HTTP/1.1\r\n\
             Host: 127.0.0.1:{}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n",
            a.port
        );
        s.write_all(request.as_bytes()).unwrap();
        let mut buf = Vec::new();
        // A connection cut off may end in a reset rather than a clean close.
        let _ = s.read_to_end(&mut buf);
        let split = buf
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .unwrap_or_else(|| panic!("no header end: {:?}", String::from_utf8_lossy(&buf)));
        let head = String::from_utf8_lossy(&buf[..split]).into_owned();
        (head, buf[split + 4..].to_vec())
    }

    fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
        head.split("\r\n")
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
    }

    #[test]
    fn a_zip_cut_off_at_the_remote_is_cut_off_here() {
        let (a, cookie) = core();
        let port = cut_off_remote(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\n\
              Transfer-Encoding: chunked\r\n\r\n5\r\nPK\x03\x04x\r\n",
        );
        connect_route(&a, "m1", route_to(port, "t"));
        let (head, body) = download_raw(&a, &cookie);
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        assert_eq!(
            header(&head, "transfer-encoding"),
            Some("chunked"),
            "{head}"
        );
        assert!(
            !body.windows(5).any(|w| w == b"0\r\n\r\n"),
            "the chunked ending was sent: {:?}",
            String::from_utf8_lossy(&body)
        );
    }

    #[test]
    fn a_file_cut_off_at_the_remote_is_short_here() {
        let (a, cookie) = core();
        let port = cut_off_remote(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\
              Content-Length: 1000\r\n\r\n0123456789",
        );
        connect_route(&a, "m1", route_to(port, "t"));
        let (head, body) = download_raw(&a, &cookie);
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        assert_eq!(header(&head, "content-length"), Some("1000"), "{head}");
        assert!(body.len() < 1000, "{} bytes", body.len());
    }
}
