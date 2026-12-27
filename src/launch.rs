use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config::Config;

/// Which model file to pass to serve: the first split-GGUF shard in models-dir,
/// otherwise the first file from config.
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

/// Which model file to pass to serve, taking the user's selection into account:
/// the first checked split-GGUF shard, otherwise the first checked .gguf,
/// otherwise fall back to resolve_serve_model.
pub fn resolve_serve_model_sel(cfg: &Config, sel: &HashSet<String>) -> PathBuf {
    if let Ok(entries) = std::fs::read_dir(&cfg.models_dir) {
        let mut shard: Option<PathBuf> = None;
        let mut any: Option<PathBuf> = None;
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !sel.contains(&name) {
                continue;
            }
            let ln = name.to_lowercase();
            if !ln.ends_with(".gguf") {
                continue;
            }
            if ln.contains("-00001-of-") {
                let better = shard
                    .as_ref()
                    .map(|f| name < f.file_name().unwrap().to_string_lossy().to_string())
                    .unwrap_or(true);
                if better {
                    shard = Some(e.path());
                }
            } else if any.is_none() {
                any = Some(e.path());
            }
        }
        if let Some(p) = shard {
            return p;
        }
        if let Some(p) = any {
            return p;
        }
    }
    resolve_serve_model(cfg)
}

/// Build the `seppia serve ...` arguments
pub fn build_args(cfg: &Config, sel: Option<&HashSet<String>>) -> Vec<String> {
    let model = match sel {
        Some(s) => resolve_serve_model_sel(cfg, s),
        None => resolve_serve_model(cfg),
    };
    let mut args: Vec<String> = vec!["serve".into(), model.display().to_string()];

    args.push("--quant".into());
    args.push(format!("kv={}", cfg.serve.kv_quant));

    args.push("--host".into());
    args.push(cfg.serve.host.clone());
    args.push("--port".into());
    args.push(cfg.serve.port.to_string());

    args.push("--ctx".into());
    args.push(cfg.serve.ctx.clone());

    // drafter: file checkboxes take precedence over the setting; when there are
    // no checkboxes (CLI) — the setting is used. Explicitly off (--drafter none),
    // since the seppia default is auto
    let ddir = cfg.drafter_dir();
    let drafter_on = match sel {
        Some(s) => std::fs::read_dir(&ddir)
            .map(|rd| {
                rd.flatten()
                    .any(|e| s.contains(&e.file_name().to_string_lossy().to_string()))
            })
            .unwrap_or(false),
        None => cfg.serve.drafter,
    };
    if drafter_on {
        args.push("--drafter".into());
        args.push("auto".into());
        if ddir.join("model.safetensors").is_file() {
            args.push("--drafter-path".into());
            args.push(ddir.display().to_string());
        }
    } else {
        args.push("--drafter".into());
        args.push("none".into());
    }

    // vision: file checkboxes take precedence over the setting; when there are
    // no checkboxes (CLI) — the setting is used. Explicitly off (--no-vision)
    let mm = cfg.mmproj();
    let vision_on = match sel {
        Some(s) => mm
            .as_ref()
            .map(|m| {
                s.contains(
                    &m.file_name()
                        .map(|x| x.to_string_lossy().to_string())
                        .unwrap_or_default(),
                )
            })
            .unwrap_or(false),
        None => cfg.serve.vision,
    };
    if vision_on {
        if let Some(m) = mm.filter(|m| m.is_file()) {
            args.push("--vision".into());
            args.push("--vision-path".into());
            args.push(m.display().to_string());
        } else {
            args.push("--no-vision".into());
        }
    } else {
        args.push("--no-vision".into());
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

    // extra parameters from [serve] (only those supported by the version)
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
    let args = build_args(cfg, None);
    println!("[launcher] {} {}", seppia.display(), args.join(" "));
    Command::new(seppia)
        .args(&args)
        .env(
            "SEPPIA_QCACHE_DIR",
            cfg.base_dir.join("cache").display().to_string(),
        )
        .status()
}
