use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config::Config;

/// Какой файл модели отдавать в serve: первый шард split-GGUF в models-dir,
/// иначе — первый файл из config.
pub fn resolve_serve_model(cfg: &Config) -> PathBuf {
    if let Ok(entries) = std::fs::read_dir(&cfg.models_dir) {
        let mut first: Option<PathBuf> = None;
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.contains("-00001-of-") && name.ends_with(".gguf") {
                let p = e.path();
                let better = first
                    .as_ref()
                    .map(|f| p.file_name().unwrap() < f.file_name().unwrap())
                    .unwrap_or(true);
                if better {
                    first = Some(p);
                }
            }
        }
        if let Some(p) = first {
            return p;
        }
    }
    cfg.serve_model()
}

/// Сборка аргументов `seppia serve ...`
pub fn build_args(cfg: &Config) -> Vec<String> {
    let mut args: Vec<String> =
        vec!["serve".into(), resolve_serve_model(cfg).display().to_string()];

    args.push("--quant".into());
    args.push(format!("kv={}", cfg.serve.kv_quant));

    args.push("--host".into());
    args.push(cfg.serve.host.clone());
    args.push("--port".into());
    args.push(cfg.serve.port.to_string());

    args.push("--ctx".into());
    args.push(cfg.serve.ctx.clone());

    if cfg.serve.drafter {
        let ddir = cfg.drafter_dir();
        if ddir.join("model.safetensors").is_file() {
            args.push("--drafter".into());
            args.push("auto".into());
            args.push("--drafter-path".into());
            args.push(ddir.display().to_string());
        }
    }

    if cfg.serve.vision {
        if let Some(mm) = cfg.mmproj() {
            if mm.is_file() {
                args.push("--vision".into());
                args.push("--mmproj".into());
                args.push(mm.display().to_string());
            }
        }
    }

    if cfg.serve.embed_host {
        args.push("--embed-host".into());
    }

    if !cfg.serve.vram_budget.trim().is_empty() {
        args.push("--vram-budget".into());
        args.push(cfg.serve.vram_budget.trim().to_string());
    }

    for tok in cfg.serve.extra.split_whitespace() {
        args.push(tok.to_string());
    }

    // дополнительные параметры из [serve] (только поддерживаемые версией)
    for (key, value) in &cfg.serve.extra_args {
        let v = value.trim();
        if v.is_empty() || v == "false" {
            continue;
        }
        args.push(format!("--{key}"));
        if v != "true" {
            args.push(v.to_string());
        }
    }

    args
}

pub fn run(seppia: &Path, cfg: &Config) -> std::io::Result<std::process::ExitStatus> {
    let args = build_args(cfg);
    println!("[launcher] {} {}", seppia.display(), args.join(" "));
    Command::new(seppia)
        .args(&args)
        .env(
            "SEPPIA_QCACHE_DIR",
            cfg.base_dir.join("cache").display().to_string(),
        )
        .status()
}
