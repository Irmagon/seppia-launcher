use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use sha2::{Digest, Sha256};

use crate::aria;
use crate::config::{Config, FileSpec};

pub struct Item {
    pub repo: String,
    pub spec: FileSpec,
    pub local: PathBuf,
}

pub fn collect(cfg: &Config) -> Vec<Item> {
    let mut items = Vec::new();
    for spec in &cfg.model.files {
        items.push(Item {
            repo: cfg.model.repo.clone(),
            spec: spec.clone(),
            local: cfg.local_path(&cfg.model, spec),
        });
    }
    if cfg.drafter.enable {
        for spec in &cfg.drafter.files {
            items.push(Item {
                repo: cfg.drafter.repo.clone(),
                spec: spec.clone(),
                local: cfg.local_path(&cfg.drafter, spec),
            });
        }
    }
    items
}

fn file_ok(local: &Path, spec: &FileSpec) -> bool {
    let Ok(meta) = fs::metadata(local) else {
        return false;
    };
    spec.size == 0 || meta.len() == spec.size
}

pub fn missing(cfg: &Config) -> Vec<Item> {
    collect(cfg)
        .into_iter()
        .filter(|it| !file_ok(&it.local, &it.spec))
        .collect()
}

pub fn mirror_urls(cfg: &Config, repo: &str, subpath: &str) -> Vec<String> {
    cfg.mirrors
        .iter()
        .map(|m| match m.as_str() {
            "hf-mirror" => format!("https://hf-mirror.com/{repo}/resolve/main/{subpath}"),
            "modelscope" => {
                format!("https://modelscope.cn/api/v1/models/{repo}/repo?Revision=master&FilePath={subpath}")
            }
            _ => format!("https://huggingface.co/{repo}/resolve/main/{subpath}"),
        })
        .collect()
}

pub fn human(bytes: u64) -> String {
    const GIB: u64 = 1024 * 1024 * 1024;
    const MIB: u64 = 1024 * 1024;
    if bytes >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB as f64)
    } else {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    }
}

#[cfg(windows)]
mod win {
    use std::path::Path;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            lpDirectoryName: *const u16,
            lpFreeBytesAvailableToCaller: *mut u64,
            lpTotalNumberOfBytes: *mut u64,
            lpTotalNumberOfFreeBytes: *mut u64,
        ) -> i32;
    }

    pub fn free_bytes(path: &Path) -> Option<u64> {
        let prefix = path
            .components()
            .next()
            .filter(|c| matches!(c, std::path::Component::Prefix(_)))?;
        let mut w: Vec<u16> = prefix.as_os_str().to_string_lossy().encode_utf16().collect();
        w.push(0);
        let mut free: u64 = 0;
        unsafe {
            if GetDiskFreeSpaceExW(w.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) != 0
            {
                Some(free)
            } else {
                None
            }
        }
    }
}

pub fn check_space(cfg: &Config, need: u64) -> Result<(), String> {
    #[cfg(windows)]
    {
        let Some(free) = win::free_bytes(&cfg.models_dir) else {
            println!("[launcher] проверка места пропущена (не удалось получить диск)");
            return Ok(());
        };
        let need_plus = need + cfg.reserve_mb.saturating_mul(1024 * 1024);
        if free < need_plus {
            return Err(format!(
                "мало места: свободно {}, нужно {} (включая резерв {} MiB)",
                human(free),
                human(need_plus),
                cfg.reserve_mb
            ));
        }
        println!(
            "[launcher] места достаточно: свободно {}, нужно {}",
            human(free),
            human(need_plus)
        );
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = cfg;
        let _ = need;
        Ok(())
    }
}

/// Проба скорости зеркал: Range-запрос первого файла модели.
pub fn probe(cfg: &Config) -> Vec<(String, u64)> {
    let first = match cfg.model.files.first() {
        Some(f) => f,
        None => return Vec::new(),
    };
    let mut out = Vec::new();
    for url in mirror_urls(cfg, &cfg.model.repo, &first.subpath) {
        let mirror = url
            .trim_start_matches("https://")
            .split('/')
            .next()
            .unwrap_or("?")
            .to_string();
        let speed = probe_one(&url, cfg.probe_bytes);
        println!("[launcher] проба {mirror}: {speed} Б/с");
        out.push((mirror, speed));
    }
    out.sort_by(|a, b| b.1.cmp(&a.1));
    out
}

fn probe_one(url: &str, bytes: u64) -> u64 {
    let start = Instant::now();
    let resp = ureq::get(url)
        .set("User-Agent", "seppia-launcher/0.1")
        .set("Range", &format!("bytes=0-{}", bytes.saturating_sub(1)))
        .timeout(std::time::Duration::from_secs(25))
        .call();
    let Ok(resp) = resp else {
        return 0;
    };
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total: u64 = 0;
    let limit = std::time::Duration::from_secs(15);
    loop {
        if start.elapsed() > limit || total >= bytes {
            break;
        }
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => total += n as u64,
        }
    }
    let secs = start.elapsed().as_secs_f64();
    if secs > 0.05 {
        (total as f64 / secs) as u64
    } else {
        0
    }
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn download_all(
    aria_path: &Path,
    cfg: &Config,
    items: &[Item],
) -> Result<(), String> {
    for (idx, item) in items.iter().enumerate() {
        let name = item
            .local
            .file_name()
            .map(|x| x.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("file{}", idx + 1));
        let uris = mirror_urls(cfg, &item.repo, &item.spec.subpath);
        println!(
            "[{}/{}] скачиваю {} ({})",
            idx + 1,
            items.len(),
            name,
            human(item.spec.size)
        );
        aria::download_file(
            aria_path,
            &uris,
            &item.local.parent().unwrap_or(cfg.models_dir.as_path()),
            &name,
            cfg.connections,
            &cfg.split,
            cfg.max_tries,
            item.spec.sha256.as_deref(),
        )?;

        // контроль размера
        let meta = fs::metadata(&item.local)
            .map_err(|e| format!("{} не появился: {e}", item.local.display()))?;
        if item.spec.size != 0 && meta.len() != item.spec.size {
            return Err(format!(
                "{}: размер {} != ожидалось {}",
                name,
                meta.len(),
                item.spec.size
            ));
        }
        // контроль sha256 (если задан и aria2 не проверял)
        if let Some(want) = &item.spec.sha256 {
            let got = sha256_file(&item.local)
                .map_err(|e| format!("sha256 {}: {e}", name))?;
            if !got.eq_ignore_ascii_case(want) {
                return Err(format!("{name}: sha256 не совпал"));
            }
        }
        println!("[launcher] готово: {name}");
    }
    Ok(())
}

pub fn status_line(cfg: &Config) -> String {
    let items = collect(cfg);
    let ok = items.iter().filter(|i| file_ok(&i.local, &i.spec)).count();
    format!("{ok}/{} файлов на месте", items.len())
}
