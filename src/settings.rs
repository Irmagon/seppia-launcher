use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const NO_WINDOW: u32 = 0x08000000;

/// Параметр секции [serve] в config.ini.
pub struct Item {
    /// ключ в [serve]
    pub key: &'static str,
    /// флаг, который должен присутствовать в `seppia serve --help-all`
    pub flag: &'static str,
    pub label: &'static str,
    pub desc: &'static str,
    /// true = булев (on/off), false = строка
    pub is_bool: bool,
}

/// Настройки serve с краткими описаниями (по документации seppia).
pub const ITEMS: &[Item] = &[
    Item {
        key: "host",
        flag: "--host",
        label: "Хост",
        desc: "Адрес, на котором сервер принимает подключения (по умолчанию 127.0.0.1)",
        is_bool: false,
    },
    Item {
        key: "port",
        flag: "--port",
        label: "Порт",
        desc: "Порт сервера (по умолчанию 8003)",
        is_bool: false,
    },
    Item {
        key: "ctx",
        flag: "--ctx",
        label: "Контекст",
        desc: "Максимальный размер контекста в токенах или auto",
        is_bool: false,
    },
    Item {
        key: "kv-quant",
        flag: "--quant",
        label: "Квант KV",
        desc: "Квантование KV-кэша: seal4, seal42, seal3, seal2, int8, fp8 и др.",
        is_bool: false,
    },
    Item {
        key: "drafter",
        flag: "--drafter",
        label: "Drafter",
        desc: "Спекулятивное декодирование через drafter (DFlash2)",
        is_bool: true,
    },
    Item {
        key: "vision",
        flag: "--vision",
        label: "Vision",
        desc: "Ввод изображений через mmproj",
        is_bool: true,
    },
    Item {
        key: "embed-host",
        flag: "--embed-host",
        label: "Эмбеддинги в RAM",
        desc: "Держать таблицу эмбеддингов в оперативной памяти",
        is_bool: true,
    },
    Item {
        key: "vram-budget",
        flag: "--vram-budget",
        label: "Бюджет VRAM",
        desc: "Ограничение видеопамяти, например 12gb; пусто = auto",
        is_bool: false,
    },
];

/// Дополнительный параметр [serve] (передаётся в seppia как --ключ значение).
pub struct AdvItem {
    /// ключ = имя флага без "--"
    pub key: &'static str,
    pub label: &'static str,
    pub desc: &'static str,
    pub is_bool: bool,
}

/// Дополнительные параметры: движок/память, семплирование, сервер.
pub const ADV_ITEMS: &[AdvItem] = &[
    // — движок и память —
    AdvItem { key: "profile", label: "Профиль GPU", desc: "Готовый профиль serving (auto, 3090, 4090, 5090, none)", is_bool: false },
    AdvItem { key: "prefill-chunk", label: "Chunk prefill", desc: "Токенов промпта на шаг prefill", is_bool: false },
    AdvItem { key: "kv-grow", label: "Рост KV-кэша", desc: "Растить KV-кэш по требованию (CUDA VMM)", is_bool: true },
    AdvItem { key: "kv-host-budget", label: "KV в RAM", desc: "Бюджет KV-кэша в RAM (например 4gb, auto, off)", is_bool: false },
    AdvItem { key: "vram-reserve", label: "Резерв VRAM", desc: "Нижний порог свободной VRAM (например 512M, 1G, off)", is_bool: false },
    AdvItem { key: "moe-host-budget", label: "MoE в RAM", desc: "Бюджет MoE-экспертов в RAM (unit обязателен; auto/off)", is_bool: false },
    AdvItem { key: "spill-mode", label: "Режим spill", desc: "Spilled-MoE: auto, hybrid (CPU+GPU LRU) или gpu", is_bool: false },
    AdvItem { key: "drafter-path", label: "Путь drafter", desc: "Веса drafter (по умолчанию <модель>/dflash2)", is_bool: false },
    // — параметры запуска модели (семплирование по умолчанию) —
    AdvItem { key: "temperature", label: "Temperature", desc: "Температура семплирования по умолчанию [0..2]", is_bool: false },
    AdvItem { key: "top-p", label: "Top-p", desc: "Nucleus-семплирование top_p (0..1]", is_bool: false },
    AdvItem { key: "top-k", label: "Top-k", desc: "top_k (0 = off)", is_bool: false },
    AdvItem { key: "min-p", label: "Min-p", desc: "min_p [0..1] (0 = off)", is_bool: false },
    AdvItem { key: "presence-penalty", label: "Presence penalty", desc: "Штраф за уже упомянутое [-2..2]", is_bool: false },
    AdvItem { key: "frequency-penalty", label: "Frequency penalty", desc: "Штраф за частоту токенов [-2..2]", is_bool: false },
    AdvItem { key: "repeat-penalty", label: "Repeat penalty", desc: "Штраф за повторы (>0, 1 = off)", is_bool: false },
    AdvItem { key: "structured-outputs", label: "Structured outputs", desc: "Принудительный JSON по схеме response_format", is_bool: true },
    AdvItem { key: "max-model-len", label: "Лимит контекста API", desc: "Переопределить лимит контекста для API", is_bool: false },
    // — сервер —
    AdvItem { key: "log-level", label: "Уровень логов", desc: "TRACE, DEBUG, INFO, WARN, ERROR, OFF", is_bool: false },
    AdvItem { key: "lang", label: "Язык UI/HUD", desc: "Локаль: auto, en, zh-CN, ja, ko, fr, de, es", is_bool: false },
    AdvItem { key: "api-key", label: "API-ключ", desc: "Ключ для защищённых маршрутов API (пусто = без авторизации)", is_bool: false },
    AdvItem { key: "cors-origin", label: "CORS origin", desc: "Access-Control-Allow-Origin (по умолчанию *, off = выкл)", is_bool: false },
    AdvItem { key: "max-connections", label: "Макс. соединений", desc: "Одновременных TCP-соединений (по умолчанию 1024)", is_bool: false },
    AdvItem { key: "max-queue", label: "Очередь запросов", desc: "Запросов в ожидании за активным (по умолчанию 64)", is_bool: false },
    AdvItem { key: "rpm-limit", label: "Лимит RPM", desc: "Запросов в минуту (0 = без лимита)", is_bool: false },
    AdvItem { key: "model-id", label: "Имя модели в API", desc: "Имя модели, отдаваемое API", is_bool: false },
];

/// Флаги, которые поддерживает установленная версия seppia (`serve --help-all`).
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

/// Точечная перезапись ключей секции [serve] в config.ini
/// (остальные строки и комментарии сохраняются).
pub fn save_serve(path: &Path, updates: &[(&str, String)]) -> std::io::Result<()> {
    let text = std::fs::read_to_string(path)?;
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();

    // индекс заголовка [serve]
    let sec = lines
        .iter()
        .position(|l| l.trim().to_lowercase() == "[serve]")
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "нет [serve]"))?;
    // конец секции: следующий заголовок [..] или EOF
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
    // недостающие ключи дописываем в конец секции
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

/// Точечная запись одного ключа произвольной секции (ключ дописывается
/// в конец секции, если его ещё нет). Комментарии и остальные строки сохраняются.
pub fn set_key(path: &Path, section: &str, key: &str, value: &str) -> std::io::Result<()> {
    let text = std::fs::read_to_string(path)?;
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();

    let header = format!("[{section}]");
    let sec = lines
        .iter()
        .position(|l| l.trim().eq_ignore_ascii_case(&header))
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, format!("нет секции [{section}]"))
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
            "[general]\nconnections = 8\n\n[serve]\n; комментарий\nhost = 127.0.0.1\nport = 8080\n\n[next]\nx = 1\n",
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
        assert!(t.contains("; комментарий"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}