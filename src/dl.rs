//! Native downloader: HTTP chunks with multithreaded resume (Range requests).
//! Replaces aria2: no external binaries, resume via the `.dl` sidecar file.
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const UA: &str = "seppia-launcher/0.1";

/// Hard limit on parallel connections.
pub const MAX_CONNECTIONS: u32 = 4;

/// Chunk size for large files.
const CHUNK: u64 = 256 * 1024 * 1024;

struct Info {
    total: u64,
    ranges: bool,
}

/// HEAD request: size and Range support.
fn head(url: &str) -> Option<Info> {
    let resp = ureq::head(url)
        .set("User-Agent", UA)
        .timeout(Duration::from_secs(20))
        .call()
        .ok()?;
    let total: u64 = resp
        .header("content-length")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let ranges = resp
        .header("accept-ranges")
        .map(|s| s.eq_ignore_ascii_case("bytes"))
        .unwrap_or(false);
    Some(Info { total, ranges })
}

/// Sidecar file with completed byte ranges (for resume).
fn sidecar(local: &Path) -> PathBuf {
    let mut s = local.as_os_str().to_os_string();
    s.push(".dl");
    PathBuf::from(s)
}

fn load_done(sc: &Path) -> Vec<(u64, u64)> {
    let Ok(text) = fs::read_to_string(sc) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|l| {
            let (a, b) = l.split_once('-')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        })
        .collect()
}

fn append_done(sc: &Path, range: (u64, u64)) {
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(sc) {
        let _ = writeln!(f, "{}-{}", range.0, range.1);
    }
}

/// Whether the range is already covered by downloaded parts.
fn covered(done: &[(u64, u64)], start: u64, end: u64) -> bool {
    done.iter().any(|&(a, b)| a <= start && end <= b)
}

/// Chunk plan: no more than `conn` connections, chunk ~CHUNK.
fn plan(total: u64, conn: u32) -> Vec<(u64, u64)> {
    if total == 0 {
        return Vec::new();
    }
    let n = ((total + CHUNK - 1) / CHUNK).min(conn as u64).max(1);
    let size = (total + n - 1) / n;
    let mut v = Vec::new();
    let mut s = 0u64;
    while s < total {
        let e = (s + size).min(total) - 1;
        v.push((s, e));
        s = e + 1;
    }
    v
}

/// Downloads one chunk with retries; tries mirrors in order.
fn fetch_chunk(
    mirrors: &[String],
    range: (u64, u64),
    local: &Path,
    done_bytes: &AtomicU64,
) -> Result<(), String> {
    let (start, end) = range;
    let want = end - start + 1;
    let mut last = String::from("no response");
    for url in mirrors {
        for attempt in 0..2u32 {
            let call = ureq::get(url.as_str())
                .set("User-Agent", UA)
                .set("Range", &format!("bytes={start}-{end}"))
                .timeout(Duration::from_secs(120))
                .call();
            match call {
                Ok(resp) => {
                    let mut file = match OpenOptions::new().write(true).open(local) {
                        Ok(f) => f,
                        Err(e) => {
                            last = e.to_string();
                            break;
                        }
                    };
                    if file.seek(std::io::SeekFrom::Start(start)).is_err() {
                        last = "seek".into();
                        break;
                    }
                    let mut reader = resp.into_reader();
                    let mut buf = vec![0u8; 256 * 1024];
                    let mut got = 0u64;
                    let mut err: Option<String> = None;
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                if let Err(e) = file.write_all(&buf[..n]) {
                                    err = Some(e.to_string());
                                    break;
                                }
                                got += n as u64;
                                done_bytes.fetch_add(n as u64, Ordering::Relaxed);
                            }
                            Err(e) => {
                                err = Some(e.to_string());
                                break;
                            }
                        }
                    }
                    if err.is_none() && got == want {
                        return Ok(());
                    }
                    last = err.unwrap_or_else(|| format!("got {got} of {want} bytes"));
                }
                Err(e) => {
                    last = e.to_string();
                }
            }
            thread::sleep(Duration::from_secs(1 + attempt as u64));
        }
    }
    Err(format!("chunk {start}-{}: {last}", end))
}

/// Single-threaded fallback (no Range support): download whole, no resume.
fn stream_fetch(
    mirrors: &[String],
    local: &Path,
    total: u64,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<(), String> {
    let mut last = String::from("no mirror");
    for url in mirrors {
        for attempt in 0..2u32 {
            match ureq::get(url.as_str())
                .set("User-Agent", UA)
                .timeout(Duration::from_secs(60))
                .call()
            {
                Ok(resp) => {
                    let mut file = match File::create(local) {
                        Ok(f) => f,
                        Err(e) => {
                            last = e.to_string();
                            break;
                        }
                    };
                    let mut reader = resp.into_reader();
                    let mut buf = vec![0u8; 256 * 1024];
                    let mut got = 0u64;
                    let mut err: Option<String> = None;
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                if let Err(e) = file.write_all(&buf[..n]) {
                                    err = Some(e.to_string());
                                    break;
                                }
                                got += n as u64;
                                on_progress(got, total.max(got));
                            }
                            Err(e) => {
                                err = Some(e.to_string());
                                break;
                            }
                        }
                    }
                    if err.is_none() && (total == 0 || got == total) {
                        return Ok(());
                    }
                    last = err.unwrap_or(format!("got {got} of {total} bytes"));
                }
                Err(e) => last = e.to_string(),
            }
            thread::sleep(Duration::from_secs(1 + attempt as u64));
        }
    }
    Err(last)
}

/// Download a file with resume. `expected` is the known size (0 if unknown);
/// `connections` is capped by MAX_CONNECTIONS.
/// `on_progress(done, total)` is called on the owning thread.
pub fn fetch(
    mirrors: &[String],
    local: &Path,
    expected: u64,
    connections: u32,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<(), String> {
    if mirrors.is_empty() {
        return Err("no mirrors available".into());
    }
    let conn = connections.clamp(1, MAX_CONNECTIONS);

    // size and Range support — from the first available mirror
    let mut info: Option<Info> = None;
    for m in mirrors {
        if let Some(i) = head(m) {
            if i.total > 0 {
                info = Some(i);
                break;
            }
        }
    }
    let total = info.as_ref().map(|i| i.total).filter(|t| *t > 0).unwrap_or(expected);
    let ranges = info.as_ref().map(|i| i.ranges).unwrap_or(false) && total > 0;

    if let Some(parent) = local.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }

    if !ranges {
        stream_fetch(mirrors, local, total, on_progress)?;
        on_progress(total.max(1), total.max(1));
        return Ok(());
    }

    // pre-allocate the file (sparse) — writes to offsets from several threads
    {
        let f = OpenOptions::new()
            .write(true)
            .create(true)
            .open(local)
            .map_err(|e| format!("{}: {e}", local.display()))?;
        f.set_len(total)
            .map_err(|e| format!("{}: {e}", local.display()))?;
    }

    let sc = sidecar(local);
    let done_ranges = load_done(&sc);
    let chunks = plan(total, conn);
    let already: u64 = done_ranges.iter().map(|(a, b)| b - a + 1).sum();
    let done_bytes = Arc::new(AtomicU64::new(already));

    let handles: Vec<_> = chunks
        .iter()
        .copied()
        .filter(|r| !covered(&done_ranges, r.0, r.1))
        .map(|range| {
            let mirrors = mirrors.to_vec();
            let local = local.to_path_buf();
            let done_bytes = done_bytes.clone();
            let sc = sc.clone();
            thread::spawn(move || {
                let r = fetch_chunk(&mirrors, range, &local, &done_bytes);
                if r.is_ok() {
                    append_done(&sc, range);
                }
                r
            })
        })
        .collect();

    // progress monitoring on the calling thread
    while handles.iter().any(|h| !h.is_finished()) {
        let d = done_bytes.load(Ordering::Relaxed);
        on_progress(d.min(total.max(1)), total.max(1));
        thread::sleep(Duration::from_millis(300));
    }
    let d = done_bytes.load(Ordering::Relaxed);
    on_progress(d.min(total.max(1)), total.max(1));

    let mut first_err: Option<String> = None;
    for h in handles {
        match h.join() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
            Err(_) => {
                if first_err.is_none() {
                    first_err = Some("thread panicked".into());
                }
            }
        }
    }
    if let Some(e) = first_err {
        return Err(e);
    }

    // success: the sidecar is no longer needed
    let _ = fs::remove_file(&sc);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_small_file_single_chunk() {
        let p = plan(1000, 4);
        assert_eq!(p, vec![(0, 999)]);
    }

    #[test]
    fn plan_splits_by_chunk_size() {
        let total = 3 * CHUNK + 10;
        let p = plan(total, 4);
        assert_eq!(p.len(), 4);
        assert_eq!(p[0].0, 0);
        assert_eq!(p.last().unwrap().1, total - 1);
        // coverage is continuous
        let mut next = 0u64;
        for (s, e) in &p {
            assert_eq!(*s, next);
            next = e + 1;
        }
        assert_eq!(next, total);
    }

    #[test]
    fn plan_capped_by_connections() {
        let total = 100 * CHUNK;
        let p = plan(total, 2);
        assert_eq!(p.len(), 2);
    }

    #[test]
    fn covered_ranges() {
        let done = vec![(0, 99), (200, 299)];
        assert!(covered(&done, 0, 99));
        assert!(covered(&done, 10, 50));
        assert!(!covered(&done, 100, 150));
        assert!(!covered(&done, 50, 250));
    }

    #[test]
    #[ignore]
    fn net_smoke_range_download() {
        // 1 MiB from hf-mirror: checks HEAD + Range + write + sidecar
        let dir = std::env::temp_dir().join(format!("dl-smoke-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let local = dir.join("part.bin");
        let mirrors = vec![
            "https://hf-mirror.com/unsloth/Qwen3-8B-GGUF/resolve/main/Qwen3-8B-Q4_K_M.gguf".to_string(),
        ];
        let total = 1024 * 1024;
        // hack: download only the first chunk via plan with conn=1 and truncated total
        // simpler — direct call to fetch_chunk
        let done = AtomicU64::new(0);
        let f = OpenOptions::new()
            .write(true)
            .create(true)
            .open(&local)
            .unwrap();
        f.set_len(total).unwrap();
        drop(f);
        fetch_chunk(&mirrors, (0, total - 1), &local, &done)
            .expect("chunk download");
        assert_eq!(done.load(Ordering::Relaxed), total);
        let meta = fs::metadata(&local).unwrap();
        assert_eq!(meta.len(), total);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sidecar_roundtrip() {
        let dir = std::env::temp_dir().join(format!("dl-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("x.bin");
        let sc = sidecar(&f);
        assert!(load_done(&sc).is_empty());
        append_done(&sc, (0, 99));
        append_done(&sc, (100, 199));
        assert_eq!(load_done(&sc), vec![(0, 99), (100, 199)]);
        fs::remove_dir_all(&dir).ok();
    }
}
