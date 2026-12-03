//! Web sources: a torrent downloads from links to its own files, with no peers at all.
//! A small HTTP server in the test serves the files with range requests.

use prism_torrent::{TorrentEngine, TorrentSource};
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PIECE: usize = 16 * 1024;

fn bstr(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(format!("{}:", s.len()).as_bytes());
    out.extend_from_slice(s);
}

fn bint(out: &mut Vec<u8>, n: usize) {
    out.extend_from_slice(format!("i{n}e").as_bytes());
}

/// A bencoded `.torrent` for `files` (relative path parts, contents); one entry = a
/// single-file torrent named `name`.
fn torrent(name: &str, files: &[(&[&str], Vec<u8>)]) -> Vec<u8> {
    let data: Vec<u8> = files.iter().flat_map(|(_, d)| d.clone()).collect();
    let pieces: Vec<u8> = data
        .chunks(PIECE)
        .flat_map(|c| Sha1::digest(c).to_vec())
        .collect();
    let mut info = b"d".to_vec();
    if files.len() == 1 {
        bstr(&mut info, b"length");
        bint(&mut info, files[0].1.len());
    } else {
        bstr(&mut info, b"files");
        info.push(b'l');
        for (path, contents) in files {
            info.push(b'd');
            bstr(&mut info, b"length");
            bint(&mut info, contents.len());
            bstr(&mut info, b"path");
            info.push(b'l');
            for part in *path {
                bstr(&mut info, part.as_bytes());
            }
            info.extend_from_slice(b"ee");
        }
        info.push(b'e');
    }
    bstr(&mut info, b"name");
    bstr(&mut info, name.as_bytes());
    bstr(&mut info, b"piece length");
    bint(&mut info, PIECE);
    bstr(&mut info, b"pieces");
    bstr(&mut info, &pieces);
    info.push(b'e');
    let mut t = b"d".to_vec();
    bstr(&mut t, b"info");
    t.extend_from_slice(&info);
    t.push(b'e');
    t
}

fn contents(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31) ^ seed ^ ((i >> 8) as u8))
        .collect()
}

/// Serves `files` (path -> contents) with range requests; a path not listed is a web page.
async fn serve(files: HashMap<String, Vec<u8>>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let files = Arc::new(files);
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else { return };
            let files = files.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let mut n = 0;
                while !buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut buf[n..]).await {
                        Ok(0) | Err(_) => return,
                        Ok(k) => n += k,
                    }
                }
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let range = req.lines().find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("range: bytes=")
                        .map(str::to_string)
                });
                let reply = match (files.get(&path), range) {
                    (Some(data), Some(r)) => {
                        let (a, b) = r.trim().split_once('-').unwrap();
                        let a: usize = a.parse().unwrap();
                        let b: usize = b.parse::<usize>().unwrap().min(data.len() - 1);
                        let mut out = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len(),
                            b - a + 1
                        )
                        .into_bytes();
                        out.extend_from_slice(&data[a..=b]);
                        out
                    }
                    _ => b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello".to_vec(),
                };
                let _ = s.write_all(&reply).await;
                let _ = s.shutdown().await;
            });
        }
    });
    format!("http://{addr}")
}

async fn wait_finished(engine: &TorrentEngine, hash: &str, secs: u64) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(secs) {
        if engine.progress(hash).is_some_and(|p| p.finished) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

#[tokio::test]
async fn a_torrent_downloads_from_links_to_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("Downloads");
    // Pieces that span both files need both links.
    let a = contents(1, 5 * PIECE + 100);
    let b = contents(2, 2 * PIECE + 5);
    let bytes = torrent("Game", &[(&["fg-01.bin"], a.clone()), (&["fg-02.bin"], b.clone())]);
    // The second file's link has another name: it is matched by its size.
    let web = serve(HashMap::from([
        ("/files/fg-01.bin".to_string(), a.clone()),
        ("/x/download?id=7".to_string(), b.clone()),
        ("/other.bin".to_string(), contents(3, 999)),
    ]))
    .await;

    let engine = TorrentEngine::start_offline(dir.path().join("default")).await.unwrap();
    let hash = engine.add(&TorrentSource::File(bytes), &out, None, false).await.unwrap();
    // No peers (offline): it can't finish on its own.
    assert!(!wait_finished(&engine, &hash, 2).await);

    let urls = vec![
        format!("{web}/files/fg-01.bin"),
        format!("{web}/x/download?id=7"),
        format!("{web}/other.bin"),
        format!("{web}/page"),
    ];
    let checks = engine.start_web_sources(&hash, &urls).await.unwrap();
    assert_eq!(checks[0].file.as_deref(), Some("fg-01.bin"), "{checks:?}");
    assert_eq!(checks[1].file.as_deref(), Some("fg-02.bin"), "{checks:?}");
    assert!(checks[2].file.is_none() && checks[2].problem.is_some(), "a file of another size is refused");
    assert!(checks[3].file.is_none() && checks[3].problem.is_some(), "a web page is refused");

    assert!(wait_finished(&engine, &hash, 60).await, "the torrent didn't finish from its web links");
    assert_eq!(std::fs::read(out.join("Game").join("fg-01.bin")).unwrap(), a);
    assert_eq!(std::fs::read(out.join("Game").join("fg-02.bin")).unwrap(), b);
    engine.shutdown().await;
}

#[tokio::test]
async fn a_link_with_other_data_cannot_damage_the_torrent() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("Downloads");
    let a = contents(4, 4 * PIECE);
    let bytes = torrent("one.bin", &[(&["one.bin"], a.clone())]);
    // Same size, other bytes: it matches by size, but no piece from it passes the check.
    let web = serve(HashMap::from([("/bad.bin".to_string(), contents(9, 4 * PIECE))])).await;

    let engine = TorrentEngine::start_offline(dir.path().join("default")).await.unwrap();
    let hash = engine.add(&TorrentSource::File(bytes), &out, None, false).await.unwrap();
    let checks = engine.start_web_sources(&hash, &[format!("{web}/bad.bin")]).await.unwrap();
    assert!(checks[0].file.is_some(), "{checks:?}");
    assert!(!wait_finished(&engine, &hash, 5).await, "wrong data must never complete the torrent");
    let p = engine.progress(&hash).unwrap();
    assert_eq!(p.downloaded, 0, "no piece of the wrong data may count");

    // The right link next to it: the torrent finishes, with the right data.
    let good = serve(HashMap::from([("/one.bin".to_string(), a.clone())])).await;
    engine
        .start_web_sources(&hash, &[format!("{web}/bad.bin"), format!("{good}/one.bin")])
        .await
        .unwrap();
    assert!(wait_finished(&engine, &hash, 60).await);
    assert_eq!(std::fs::read(out.join("one.bin")).unwrap(), a);
    engine.shutdown().await;
}
