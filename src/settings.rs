use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const NO_WINDOW: u32 = 0x08000000;

/// A [serve] section parameter in config.ini.
pub struct Item {
    /// key in [serve]
    pub key: &'static str,
    /// flag that must be present in `seppia serve --help-all`
    pub flag: &'static str,
    pub label: &'static str,
    pub desc: &'static str,
    /// true = boolean (on/off), false = string
    pub is_bool: bool,
}

/// Serve settings with short descriptions (per the seppia documentation).
pub const ITEMS: &[Item] = &[
    Item {
        key: "host",
        flag: "--host",
        label: "Host",
        desc: "Address the server accepts connections on (default 127.0.0.1)",
        is_bool: false,
    },
    Item {
        key: "port",
        flag: "--port",
        label: "Port",
        desc: "Server port (default 8003)",
        is_bool: false,
    },
    Item {
        key: "ctx",
        flag: "--ctx",
        label: "Context",
        desc: "Maximum context size in tokens, or auto",
        is_bool: false,
    },
    Item {
        key: "kv-quant",
        flag: "--quant",
        label: "KV quant",
        desc: "KV cache quantization: seal4, seal42, seal3, seal2, int8, fp8, etc.",
        is_bool: false,
    },
    Item {
        key: "drafter",
        flag: "--drafter",
        label: "Drafter",
        desc: "Speculative decoding via drafter (DFlash2)",
        is_bool: true,
    },
    Item {
        key: "vision",
        flag: "--vision",
        label: "Vision",
        desc: "Image input via mmproj",
        is_bool: true,
    },
    Item {
        key: "embed-host",
        flag: "--embed-host",
        label: "Embeddings in RAM",
        desc: "Keep the embedding table in system memory",
        is_bool: true,
    },
    Item {
        key: "vram-budget",
        flag: "--vram-budget",
        label: "VRAM budget",
        desc: "Video memory limit, e.g. 12gb; empty = auto",
        is_bool: false,
    },
];

/// Additional [serve] parameter (passed to seppia as --key value).
pub struct AdvItem {
    /// key = flag name without "--"
    pub key: &'static str,
    pub label: &'static str,
    pub desc: &'static str,
    pub is_bool: bool,
}

/// Additional parameters: engine/memory, sampling, server.
pub const ADV_ITEMS: &[AdvItem] = &[
    // — engine and memory —
    AdvItem { key: "profile", label: "GPU profile", desc: "Ready-made serving profile (auto, 3090, 4090, 5090, none)", is_bool: false },
    AdvItem { key: "prefill-chunk", label: "Chunk prefill", desc: "Prompt tokens per prefill step", is_bool: false },
    AdvItem { key: "kv-grow", label: "KV growth", desc: "Grow the KV cache on demand (CUDA VMM)", is_bool: true },
    AdvItem { key: "kv-host-budget", label: "KV in RAM", desc: "KV cache budget in RAM (e.g. 4gb, auto, off)", is_bool: false },
    AdvItem { key: "vram-reserve", label: "VRAM reserve", desc: "Lower threshold of free VRAM (e.g. 512M, 1G, off)", is_bool: false },
    AdvItem { key: "moe-host-budget", label: "MoE in RAM", desc: "MoE experts budget in RAM (unit required; auto/off)", is_bool: false },
    AdvItem { key: "spill-mode", label: "Spill mode", desc: "Spilled-MoE: auto, hybrid (CPU+GPU LRU) or gpu", is_bool: false },
    AdvItem { key: "drafter-path", label: "Drafter path", desc: "Drafter weights (default <model>/dflash2)", is_bool: false },
    // — model launch parameters (default sampling) —
    AdvItem { key: "temperature", label: "Temperature", desc: "Default sampling temperature [0..2]", is_bool: false },
    AdvItem { key: "top-p", label: "Top-p", desc: "Nucleus sampling top_p (0..1]", is_bool: false },
    AdvItem { key: "top-k", label: "Top-k", desc: "top_k (0 = off)", is_bool: false },
    AdvItem { key: "min-p", label: "Min-p", desc: "min_p [0..1] (0 = off)", is_bool: false },
    AdvItem { key: "presence-penalty", label: "Presence penalty", desc: "Penalty for already mentioned tokens [-2..2]", is_bool: false },
    AdvItem { key: "frequency-penalty", label: "Frequency penalty", desc: "Penalty for token frequency [-2..2]", is_bool: false },
    AdvItem { key: "repeat-penalty", label: "Repeat penalty", desc: "Penalty for repeats (>0, 1 = off)", is_bool: false },
    AdvItem { key: "structured-outputs", label: "Structured outputs", desc: "Force JSON per response_format schema", is_bool: true },
    AdvItem { key: "max-model-len", label: "API context limit", desc: "Override the context limit for the API", is_bool: false },
    // — server —
    AdvItem { key: "log-level", label: "Log level", desc: "TRACE, DEBUG, INFO, WARN, ERROR, OFF", is_bool: false },
    AdvItem { key: "lang", label: "UI/HUD language", desc: "Locale: auto, en, zh-CN, ja, ko, fr, de, es", is_bool: false },
    AdvItem { key: "api-key", label: "API key", desc: "Key for protected API routes (empty = no auth)", is_bool: false },
    AdvItem { key: "cors-origin", label: "CORS origin", desc: "Access-Control-Allow-Origin (default *, off = disabled)", is_bool: false },
    AdvItem { key: "max-connections", label: "Max connections", desc: "Simultaneous TCP connections (default 1024)", is_bool: false },
    AdvItem { key: "max-queue", label: "Request queue", desc: "Requests waiting behind the active one (default 64)", is_bool: false },
    AdvItem { key: "rpm-limit", label: "RPM limit", desc: "Requests per minute (0 = no limit)", is_bool: false },
    AdvItem { key: "model-id", label: "Model name in API", desc: "Model name exposed by the API", is_bool: false },
];

/// Flags supported by the installed seppia version (`serve --help-all`).
pub fn available_flags(seppia: &Path) -> HashSet<String> {
    let mut out = HashSet::new();
    if !seppia.is_file() {
        return out;
    }
    let mut cmd = Command::new(seppia);
    cmd.args(["serve", "--help-all"]);
    #[cfg(windows)]
    cmd.creation_flags(NO_WINDOW);
    if let Ok(o) = cmd.output() {
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        for tok in text.split_whitespace() {
            if tok.starts_with("--") {
                out.insert(tok.trim_end_matches(',').to_string());
            }
        }
    }
    out
}

/// Targeted rewrite of [serve] section keys in config.ini
/// (other lines and comments are preserved).
pub fn save_serve(path: &Path, updates: &[(&str, String)]) -> std::io::Result<()> {
    let text = std::fs::read_to_string(path)?;
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();

    // index of the [serve] header
    let sec = lines
        .iter()
        .position(|l| l.trim().to_lowercase() == "[serve]")
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no [serve]"))?;
    // end of section: the next [..] header or EOF
    let end = lines[sec + 1..]
        .iter()
        .position(|l| l.trim().starts_with('['))
        .map(|p| sec + 1 + p)
        .unwrap_or(lines.len());

    let mut done: Vec<&str> = Vec::new();
    for (key, value) in updates {
        let mut replaced = false;
        for i in (sec + 1)..end {
            let t = lines[i].trim();
            if t.starts_with(';') || t.is_empty() {
                continue;
            }
            if let Some((k, _)) = t.split_once('=') {
                if k.trim().eq_ignore_ascii_case(key) {
                    lines[i] = format!("{key} = {value}");
                    replaced = true;
                    break;
                }
            }
        }
        if !replaced {
            done.push(*key);
        }
    }
    // missing keys are appended to the end of the section
    if !done.is_empty() {
        let insert_at = end;
        let mut extra: Vec<String> = Vec::new();
        for (key, value) in updates.iter().filter(|(k, _)| done.contains(k)) {
            extra.push(format!("{key} = {value}"));
        }
        for (i, l) in extra.into_iter().enumerate() {
            lines.insert(insert_at + i, l);
        }
    }

    let mut out = lines.join("\r\n");
    out.push_str("\r\n");
    std::fs::write(path, out)
}

/// Targeted write of a single key in an arbitrary section (the key is appended
/// to the end of the section if not present yet). Comments and other lines are preserved.
pub fn set_key(path: &Path, section: &str, key: &str, value: &str) -> std::io::Result<()> {
    let text = std::fs::read_to_string(path)?;
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();

    let header = format!("[{section}]");
    let sec = lines
        .iter()
        .position(|l| l.trim().eq_ignore_ascii_case(&header))
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, format!("no [{section}] section"))
        })?;
    let end = lines[sec + 1..]
        .iter()
        .position(|l| l.trim().starts_with('['))
        .map(|p| sec + 1 + p)
        .unwrap_or(lines.len());

    for i in (sec + 1)..end {
        let t = lines[i].trim();
        if t.starts_with(';') || t.is_empty() {
            continue;
        }
        if let Some((k, _)) = t.split_once('=') {
            if k.trim().eq_ignore_ascii_case(key) {
                lines[i] = format!("{key} = {value}");
                std::fs::write(path, lines.join("\r\n") + "\r\n")?;
                return Ok(());
            }
        }
    }
    lines.insert(end, format!("{key} = {value}"));
    std::fs::write(path, lines.join("\r\n") + "\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_replaces_and_appends() {
        let dir = std::env::temp_dir().join("seppia-settings-test");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("config.ini");
        std::fs::write(
            &p,
            "[general]\nconnections = 8\n\n[serve]\n; comment\nhost = 127.0.0.1\nport = 8080\n\n[next]\nx = 1\n",
        )
        .unwrap();
        save_serve(
            &p,
            &[
                ("port", "9090".to_string()),
                ("ctx", "auto".to_string()),
            ],
        )
        .unwrap();
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(t.contains("port = 9090"));
        assert!(t.contains("ctx = auto"));
        assert!(t.contains("host = 127.0.0.1"));
        assert!(t.contains("[next]"));
        assert!(t.contains("; comment"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}