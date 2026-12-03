//! Web sources for torrents: links to the torrent's own files (the same file on a web server).
//! Workers download whole pieces from them with range requests while peers download others;
//! librqbit (patched, `vendor/librqbit`) reserves each piece for one of them at a time and
//! checks every piece against the torrent's hash, so a wrong link can't damage the download.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::atomic::{AtomicU16, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use crate::ManagedTorrentHandle;
use serde::{Deserialize, Serialize};

use crate::TorrentFile;

/// Downloads at once from all the links of one torrent.
const MAX_WORKERS: usize = 16;
const PER_LINK: usize = 4;
/// A link that failed rests this long before it's tried again.
const BENCH: Duration = Duration::from_secs(60);
/// Pieces from a link that didn't match the torrent before it's dropped.
const MAX_MISMATCHES: u32 = 3;

/// What a link turned out to be.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WebSourceCheck {
    pub url: String,
    /// The torrent file it serves, when it matches one.
    pub file: Option<String>,
    /// Why it can't be used.
    pub problem: Option<String>,
}

pub(crate) fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!("Prism/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(180))
        .build()
        .unwrap_or_default()
}

/// Which of `files` the link serves: the one of the same size (by name when several are).
pub(crate) async fn check(client: &reqwest::Client, files: &[TorrentFile], url: &str) -> (WebSourceCheck, Option<usize>) {
    let mut out = WebSourceCheck { url: url.to_string(), file: None, problem: None };
    match probe(client, url).await {
        Err(e) => {
            out.problem = Some(format!("{e:#}"));
            (out, None)
        }
        Ok(size) => match pick_file(files, url, size) {
            Some(f) => {
                out.file = Some(f.path.clone());
                (out, Some(f.index))
            }
            None => {
                out.problem = Some(format!(
                    "Its file ({}) is not one of the files in this torrent",
                    human(size)
                ));
                (out, None)
            }
        },
    }
}

fn pick_file<'a>(files: &'a [TorrentFile], url: &str, size: u64) -> Option<&'a TorrentFile> {
    let same: Vec<&TorrentFile> = files.iter().filter(|f| f.size == size).collect();
    if same.len() <= 1 {
        return same.first().copied();
    }
    let name = url_file_name(url)?.to_lowercase();
    same.into_iter().find(|f| {
        f.path
            .rsplit(['/', '\\'])
            .next()
            .is_some_and(|n| n.to_lowercase() == name)
    })
}

/// The size of the file behind `url`, when its server can send parts of it.
async fn probe(client: &reqwest::Client, url: &str) -> Result<u64> {
    let u = url::Url::parse(url.trim()).map_err(|_| anyhow!("Not a link"))?;
    if !matches!(u.scheme(), "http" | "https") {
        bail!("Only http and https links can be used");
    }
    let resp = client
        .get(u)
        .header(reqwest::header::RANGE, "bytes=0-0")
        .send()
        .await
        .map_err(|e| anyhow!("Could not reach it: {}", e.without_url()))?;
    let status = resp.status();
    let html = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t.to_ascii_lowercase().starts_with("text/html"));
    if html {
        bail!("It opens a web page, not the file itself");
    }
    if status.as_u16() == 200 {
        bail!("Its server can't send parts of the file");
    }
    if status.as_u16() != 206 {
        bail!("The server answered {status}");
    }
    let range = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    range
        .rsplit('/')
        .next()
        .and_then(|t| t.trim().parse().ok())
        .ok_or_else(|| anyhow!("The server doesn't say how big the file is"))
}

fn url_file_name(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    let last = u.path_segments()?.rev().find(|s| !s.is_empty())?;
    Some(percent_decode(last))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn human(bytes: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{bytes} bytes")
    }
}

/// One link to one of the torrent's files.
struct Link {
    url: url::Url,
    benched_until: Mutex<Option<Instant>>,
    mismatches: AtomicU32,
}

impl Link {
    fn usable(&self, now: Instant) -> bool {
        self.mismatches.load(Ordering::Relaxed) < MAX_MISMATCHES
            && self.benched_until.lock().unwrap().is_none_or(|t| t <= now)
    }
    fn bench(&self) {
        *self.benched_until.lock().unwrap() = Some(Instant::now() + BENCH);
    }
}

/// The links of one torrent, by file index.
struct Links {
    by_file: HashMap<usize, Vec<Link>>,
    next: AtomicUsize,
}

impl Links {
    fn usable(&self, file: usize, now: Instant) -> bool {
        self.by_file.get(&file).is_some_and(|l| l.iter().any(|l| l.usable(now)))
    }
    /// A usable link for `file`, in turn.
    fn pick(&self, file: usize) -> Option<&Link> {
        let links = self.by_file.get(&file)?;
        let now = Instant::now();
        let start = self.next.fetch_add(1, Ordering::Relaxed);
        (0..links.len())
            .map(|i| &links[(start + i) % links.len()])
            .find(|l| l.usable(now))
    }
}

/// Downloads a torrent's pieces from its web links until dropped.
pub(crate) struct Seeder {
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for Seeder {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

/// A handle no real peer has, for each worker (the torrent tracks reserved pieces by it).
fn worker_addr() -> SocketAddr {
    static NEXT: AtomicU16 = AtomicU16::new(1);
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, NEXT.fetch_add(1, Ordering::Relaxed)))
}

pub(crate) fn spawn(handle: ManagedTorrentHandle, links: Vec<(usize, url::Url)>, client: reqwest::Client) -> Seeder {
    let n = (links.len() * PER_LINK).clamp(1, MAX_WORKERS);
    let mut by_file: HashMap<usize, Vec<Link>> = HashMap::new();
    for (file, url) in links {
        by_file.entry(file).or_default().push(Link {
            url,
            benched_until: Mutex::new(None),
            mismatches: AtomicU32::new(0),
        });
    }
    let links = Arc::new(Links { by_file, next: AtomicUsize::new(0) });
    let tasks = (0..n)
        .map(|_| tokio::spawn(worker(handle.clone(), links.clone(), client.clone(), worker_addr())))
        .collect();
    Seeder { tasks }
}

async fn worker(handle: ManagedTorrentHandle, links: Arc<Links>, client: reqwest::Client, who: SocketAddr) {
    loop {
        let Some(live) = handle.live() else {
            tokio::time::sleep(Duration::from_secs(3)).await;
            continue;
        };
        let now = Instant::now();
        let piece = live.webseed_acquire(who, |p| {
            live.webseed_spans(p)
                .iter()
                .all(|s| s.padding || links.usable(s.file, now))
        });
        let Some(piece) = piece else {
            if handle.stats().finished {
                return;
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };
        let spans = live.webseed_spans(piece);
        let (data, used) = match fetch(&client, &links, &spans).await {
            Ok(d) => d,
            Err(e) => {
                tracing::debug!(piece, "web source: {e:#}");
                live.webseed_release(who);
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let l = live.clone();
        let written = tokio::task::spawn_blocking(move || l.webseed_write(who, piece, &data)).await;
        match written {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                tracing::warn!(piece, "web source piece rejected: {e:#}");
                for link in used {
                    let link = &links.by_file[&link.0][link.1];
                    link.mismatches.fetch_add(1, Ordering::Relaxed);
                }
                live.webseed_release(who);
            }
            Err(_) => live.webseed_release(who),
        }
    }
}

/// Downloads `spans` (one piece) and the links used, as (file, index in its list).
async fn fetch(
    client: &reqwest::Client,
    links: &Links,
    spans: &[librqbit::WebSeedSpan],
) -> Result<(Vec<u8>, Vec<(usize, usize)>)> {
    let total: u64 = spans.iter().map(|s| s.len).sum();
    let mut data = Vec::with_capacity(total as usize);
    let mut used = Vec::new();
    for s in spans {
        if s.padding {
            data.resize(data.len() + s.len as usize, 0);
            continue;
        }
        let link = links.pick(s.file).context("no usable link for this file")?;
        let idx = links.by_file[&s.file]
            .iter()
            .position(|l| std::ptr::eq(l, link))
            .unwrap_or(0);
        match get_range(client, &link.url, s.offset, s.len).await {
            Ok(bytes) => {
                data.extend_from_slice(&bytes);
                used.push((s.file, idx));
            }
            Err(e) => {
                link.bench();
                return Err(e.context(format!("{}", link.url.host_str().unwrap_or(""))));
            }
        }
    }
    Ok((data, used))
}

async fn get_range(client: &reqwest::Client, url: &url::Url, offset: u64, len: u64) -> Result<bytes::Bytes> {
    let end = offset + len - 1;
    let resp = client
        .get(url.clone())
        .header(reqwest::header::RANGE, format!("bytes={offset}-{end}"))
        .send()
        .await
        .map_err(|e| anyhow!("{}", e.without_url()))?;
    if resp.status().as_u16() != 206 {
        bail!("server answered {}", resp.status());
    }
    let bytes = resp.bytes().await.map_err(|e| anyhow!("{}", e.without_url()))?;
    if bytes.len() as u64 != len {
        bail!("server sent {} bytes instead of {len}", bytes.len());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(index: usize, path: &str, size: u64) -> TorrentFile {
        TorrentFile { index, path: path.into(), size }
    }

    #[test]
    fn links_match_files_by_size_then_name() {
        let files = [f(0, "Game/fg-01.bin", 100), f(1, "Game/fg-02.bin", 50), f(2, "Game/a.txt", 50)];
        assert_eq!(pick_file(&files, "https://x.org/whatever", 100).map(|f| f.index), Some(0));
        assert_eq!(pick_file(&files, "https://x.org/d/fg-02.bin", 50).map(|f| f.index), Some(1));
        assert_eq!(pick_file(&files, "https://x.org/d/A.TXT", 50).map(|f| f.index), Some(2));
        assert_eq!(pick_file(&files, "https://x.org/d/other", 50), None);
        assert_eq!(pick_file(&files, "https://x.org/fg-01.bin", 7), None);
        assert_eq!(url_file_name("https://x.org/a%20b/fg%2D01.bin?x=1").as_deref(), Some("fg-01.bin"));
    }
}
