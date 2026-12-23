use std::time::Duration;

use serde_json::Value;

const UA: &str = "seppia-launcher/0.1";

/// Список файлов репозитория HF (path, size) через API tree с пагинацией.
pub fn list_files(repo: &str) -> Result<Vec<(String, u64)>, String> {
    let mut out = Vec::new();
    for host in ["huggingface.co", "hf-mirror.com"] {
        match fetch_all(host, repo) {
            Ok(v) => {
                out = v;
                break;
            }
            Err(e) => {
                if host == "hf-mirror.com" {
                    return Err(e);
                }
            }
        }
    }
    if out.is_empty() {
        return Err(format!("в репозитории {repo} не найдено файлов"));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn fetch_all(host: &str, repo: &str) -> Result<Vec<(String, u64)>, String> {
    let mut url = format!("https://{host}/api/models/{repo}/tree/main?recursive=true");
    let mut out = Vec::new();
    for _page in 0..10 {
        let resp = ureq::get(&url)
            .set("User-Agent", UA)
            .timeout(Duration::from_secs(30))
            .call()
            .map_err(|e| format!("{host}: {e}"))?;
        let link = resp.header("link").map(|s| s.to_string());
        let text = resp.into_string().map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let arr = v.as_array().ok_or("неожиданный ответ API")?;
        for e in arr {
            if e["type"].as_str() == Some("file") {
                let path = e["path"].as_str().unwrap_or_default().to_string();
                let size = e["size"].as_u64().unwrap_or(0);
                if !path.is_empty() {
                    out.push((path, size));
                }
            }
        }
        // следующая страница из Link: <...>; rel="next"
        let Some(link) = link else { break };
        let Some(next) = link.split(',').find_map(|part| {
            let part = part.trim();
            if part.contains("rel=\"next\"") {
                part.split('<')
                    .nth(1)
                    .and_then(|s| s.split('>').next())
                    .map(|s| s.to_string())
            } else {
                None
            }
        }) else {
            break;
        };
        url = next;
    }
    Ok(out)
}
