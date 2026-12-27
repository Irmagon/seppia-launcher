use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct FileSpec {
    pub subpath: String,
    pub size: u64,
    pub sha256: Option<String>,
}

#[derive(Clone)]
pub struct RepoSpec {
    pub repo: String,
    /// Local subdirectory inside models-dir (None = directly in models-dir)
    pub subdir: Option<String>,
    pub enable: bool,
    pub files: Vec<FileSpec>,
}

#[derive(Clone)]
pub struct ServeOpts {
    pub host: String,
    pub port: u16,
    pub ctx: String,
    pub kv_quant: String,
    pub drafter: bool,
    pub vision: bool,
    pub embed_host: bool,
    pub vram_budget: String,
    pub extra: String,
    /// Other [serve] keys known only to this seppia version:
    /// (flag_name_without_dashes, value); value "true" = flag only
    pub extra_args: Vec<(String, String)>,
}

#[derive(Clone)]
pub struct Config {
    pub base_dir: PathBuf,
    pub models_dir: PathBuf,
    /// Drafter directory override (None = models-dir/subdir)
    pub drafter_dir: Option<PathBuf>,
    /// mmproj directory override (None = models-dir)
    pub mmproj_dir: Option<PathBuf>,
    pub model_name: String,
    pub mirrors: Vec<String>,
    pub connections: u32,
    pub reserve_mb: u64,
    pub confirm: bool,
    pub probe: bool,
    pub probe_bytes: u64,
    pub model: RepoSpec,
    pub drafter: RepoSpec,
    pub serve: ServeOpts,
}

type Sections = HashMap<String, HashMap<String, String>>;

fn parse_text(text: &str) -> Sections {
    let mut sections: Sections = HashMap::new();
    let mut cur: Option<String> = None;
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with(';') || t.starts_with('#') {
            continue;
        }
        if t.starts_with('[') && t.ends_with(']') {
            let name = t[1..t.len() - 1].trim().to_lowercase();
            sections.entry(name.clone()).or_default();
            cur = Some(name);
            continue;
        }
        if let Some(sec) = &cur {
            if let Some((k, v)) = t.split_once('=') {
                sections
                    .get_mut(sec)
                    .unwrap()
                    .insert(k.trim().to_lowercase(), v.trim().to_string());
            }
        }
    }
    sections
}

fn s(sections: &Sections, sec: &str, key: &str) -> Option<String> {
    sections.get(sec)?.get(key).cloned()
}

/// Looks for config.ini next to the exe, then in cwd; creates a default one if missing.
pub fn locate() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|x| x.to_path_buf()))
        .unwrap_or_default();
    for cand in [
        exe_dir.join("config.ini"),
        std::env::current_dir().unwrap_or_default().join("config.ini"),
    ] {
        if cand.is_file() {
            return cand;
        }
    }
    let fresh = exe_dir.join("config.ini");
    if fs::write(&fresh, DEFAULT_INI).is_ok() {
        return fresh;
    }
    fresh
}

fn boolean(v: &str, def: bool) -> bool {
    match v.to_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" => false,
        _ => def,
    }
}

fn parse_repo(sections: &Sections, sec: &str, default_enable: bool) -> RepoSpec {
    let repo = s(sections, sec, "repo").unwrap_or_default();
    let subdir = s(sections, sec, "subdir").filter(|x| !x.is_empty());
    let enable = s(sections, sec, "enable")
        .map(|v| boolean(&v, default_enable))
        .unwrap_or(default_enable);

    let props = sections.get(sec);
    let mut numbered: Vec<(u32, String, String)> = Vec::new();
    if let Some(props) = props {
        for (k, v) in props {
            if let Some(rest) = k.strip_prefix("file") {
                if let Ok(n) = rest.parse::<u32>() {
                    if let Some((p, sz)) = v.split_once('|') {
                        numbered.push((
                            n,
                            p.trim().to_string(),
                            sz.trim().to_string(),
                        ));
                    }
                }
            }
        }
    }
    numbered.sort_by_key(|x| x.0);
    let mut files: Vec<FileSpec> = Vec::new();
    for (n, path, size) in numbered {
        let sha = props
            .and_then(|p| p.get(&format!("file{n}-sha256")))
            .filter(|x| !x.is_empty())
            .cloned();
        files.push(FileSpec {
            subpath: path,
            size: size.parse().unwrap_or(0),
            sha256: sha,
        });
    }

    RepoSpec {
        repo,
        subdir,
        enable,
        files,
    }
}

pub const DEFAULT_INI: &str = r#"; ============================================================
;  seppia launcher — config.ini
;  Models: https://github.com/sfumato-ai/seppia (see the Supported Models section)
; ============================================================

[general]
; mirrors in priority order: huggingface, hf-mirror, modelscope
mirrors = huggingface,hf-mirror,modelscope
; number of parallel connections during download (at most 4)
connections = 4
; extra free disk space beyond the download size, in MiB
reserve-mb = 512
; ask for confirmation before downloading
confirm = true
; measure mirror speed before downloading
probe = true
; probe size, in bytes
probe-bytes = 33554432
; models directory (relative to config.ini)
models-dir = models

[model]
name = Qwen4-35B-A3B UD-IQ4_XS
repo = unsloth/Qwen4-35B-A3B-GGUF
; Reference sizes of the default model (for validating downloads).
; The "Download models" button in the GUI / the CLI menu item downloads
; exactly this default model. Other quantizations/repositories are chosen
; via the HF browser (the "HF repository" field + "Load list") — sizes there
; come from the HF API and the ini check does not apply.
; Format: file = path in the repository|size in bytes (0 = do not check)
file1 = UD-IQ4_XS/Qwen4-35B-A3B-UD-IQ4_XS-00001-of-00002.gguf|20516282464
file2 = UD-IQ4_XS/Qwen4-35B-A3B-UD-IQ4_XS-00002-of-00002.gguf|11520258240
file3 = mmproj-F16.gguf|899283200
; checksums (optional): file1-sha256 = <hex>

[drafter]
enable = true
repo = RadixArk/Qwen4-35B-A3B-Dflash2
subdir = dflash2
file1 = model.safetensors|790326352
file2 = config.json|2072
file3 = configuration.json|73

[serve]
; defaults tuned for 16GB VRAM + 64GB RAM
host = 127.0.0.1
port = 8080
; context: auto | number (262144 is too much for 16GB VRAM; 65536 is safe)
ctx = 65536
; KV quantization: seal42 — compact KV, saves VRAM
kv-quant = seal42
; drafter: true/false (use the downloaded DFlash2)
drafter = true
; vision via mmproj: true/false (off — saves memory)
vision = false
; keep the embedding table in RAM: true/false
embed-host = true
; VRAM budget (empty = auto): e.g. 12gb
vram-budget =
; extra seppia serve arguments (verbatim)
extra =
; — advanced —
profile =
prefill-chunk =
kv-grow = true
; KV cache spilled to RAM when VRAM runs out
kv-host-budget = 8gb
; VRAM reserved for desktop/drivers
vram-reserve = 1G
; MoE experts in RAM (model is ~32GB, does not fit entirely in 16GB VRAM)
moe-host-budget = 24gb
; spilled-MoE: hybrid = hot layers on GPU, the rest in RAM
spill-mode = hybrid
drafter-path =
; default sampling (Qwen recommendations for A3B)
temperature = 0.6
top-p = 0.95
top-k = 20
min-p =
presence-penalty =
frequency-penalty =
repeat-penalty =
structured-outputs =
max-model-len =
log-level =
lang =
api-key = seppia
cors-origin =
max-connections =
max-queue =
rpm-limit =
model-id =
"#;

impl Config {
    pub fn load(path: &Path) -> Result<Config, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        let sections = parse_text(&text);

        let models_dir = match s(&sections, "general", "models-dir") {
            Some(d) if !d.trim().is_empty() => {
                let p = Path::new(d.trim());
                if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    path.parent().unwrap_or(Path::new(".")).join(p)
                }
            }
            _ => path.parent().unwrap_or(Path::new(".")).join("models"),
        };

        let mirrors_raw = s(&sections, "general", "mirrors")
            .unwrap_or_else(|| "huggingface,hf-mirror,modelscope".into());
        let mirrors: Vec<String> = mirrors_raw
            .split(',')
            .map(|x| x.trim().to_lowercase())
            .filter(|x| !x.is_empty())
            .collect();

        let opt_dir = |key: &str| -> Option<PathBuf> {
            s(&sections, "general", key)
                .filter(|d| !d.trim().is_empty())
                .map(|d| {
                    let p = Path::new(d.trim());
                    if p.is_absolute() {
                        p.to_path_buf()
                    } else {
                        path.parent().unwrap_or(Path::new(".")).join(p)
                    }
                })
        };

        let cfg = Config {
            base_dir: path.parent().unwrap_or(Path::new(".")).to_path_buf(),
            models_dir,
            drafter_dir: opt_dir("drafter-dir"),
            mmproj_dir: opt_dir("mmproj-dir"),
            model_name: s(&sections, "model", "name")
                .unwrap_or_else(|| "model".to_string()),
            mirrors: if mirrors.is_empty() {
                vec!["huggingface".into()]
            } else {
                mirrors
            },
            connections: s(&sections, "general", "connections")
                .and_then(|v| v.parse().ok())
                .unwrap_or(4),
            reserve_mb: s(&sections, "general", "reserve-mb")
                .and_then(|v| v.parse().ok())
                .unwrap_or(512),
            confirm: s(&sections, "general", "confirm")
                .map(|v| boolean(&v, true))
                .unwrap_or(true),
            probe: s(&sections, "general", "probe")
                .map(|v| boolean(&v, true))
                .unwrap_or(true),
            probe_bytes: s(&sections, "general", "probe-bytes")
                .and_then(|v| v.parse().ok())
                .unwrap_or(32 * 1024 * 1024),
            model: parse_repo(&sections, "model", true),
            drafter: parse_repo(&sections, "drafter", true),
            serve: ServeOpts {
                host: s(&sections, "serve", "host")
                    .unwrap_or_else(|| "127.0.0.1".to_string()),
                port: s(&sections, "serve", "port")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(8080),
                ctx: s(&sections, "serve", "ctx")
                    .unwrap_or_else(|| "auto".to_string()),
                kv_quant: s(&sections, "serve", "kv-quant")
                    .unwrap_or_else(|| "seal4".to_string()),
                drafter: s(&sections, "serve", "drafter")
                    .map(|v| boolean(&v, true))
                    .unwrap_or(true),
                vision: s(&sections, "serve", "vision")
                    .map(|v| boolean(&v, true))
                    .unwrap_or(true),
                embed_host: s(&sections, "serve", "embed-host")
                    .map(|v| boolean(&v, true))
                    .unwrap_or(true),
                vram_budget: s(&sections, "serve", "vram-budget")
                    .unwrap_or_default(),
                extra: s(&sections, "serve", "extra").unwrap_or_default(),
                extra_args: {
                    const KNOWN: &[&str] = &[
                        "host", "port", "ctx", "kv-quant", "drafter", "vision", "embed-host",
                        "vram-budget", "extra",
                    ];
                    let mut v: Vec<(String, String)> = sections
                        .get("serve")
                        .map(|m| {
                            m.iter()
                                .filter(|(k, _)| !KNOWN.contains(&k.as_str()))
                                .map(|(k, val)| (k.clone(), val.clone()))
                                .collect()
                        })
                        .unwrap_or_default();
                    v.sort();
                    v
                },
            },
        };

        if cfg.model.repo.is_empty() || cfg.model.files.is_empty() {
            return Err(format!(
                "{} has no [model] repo and files set",
                path.display()
            ));
        }
        Ok(cfg)
    }

    /// Local path of a model/drafter file
    pub fn local_path(&self, repo: &RepoSpec, f: &FileSpec) -> PathBuf {
        let name = Path::new(&f.subpath)
            .file_name()
            .map(|x| x.to_string_lossy().to_string())
            .unwrap_or_else(|| f.subpath.clone());
        match &repo.subdir {
            Some(sd) => self.models_dir.join(sd).join(name),
            None => self.models_dir.join(name),
        }
    }

    /// First file of the main model (the shard passed to serve)
    pub fn serve_model(&self) -> PathBuf {
        self.model
            .files
            .first()
            .map(|f| self.local_path(&self.model, f))
            .unwrap_or_else(|| self.models_dir.clone())
    }

    pub fn drafter_dir(&self) -> PathBuf {
        if let Some(p) = &self.drafter_dir {
            return p.clone();
        }
        match &self.drafter.subdir {
            Some(sd) => self.models_dir.join(sd),
            None => self.models_dir.clone(),
        }
    }

    pub fn mmproj_dir(&self) -> PathBuf {
        self.mmproj_dir
            .clone()
            .unwrap_or_else(|| self.models_dir.clone())
    }

    pub fn mmproj(&self) -> Option<PathBuf> {
        let entries = fs::read_dir(self.mmproj_dir()).ok()?;
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.starts_with("mmproj") && name.ends_with(".gguf") {
                return Some(e.path());
            }
        }
        None
    }
}
