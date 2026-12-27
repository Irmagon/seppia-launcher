# Seppia Launcher

An interactive launcher for the [**seppia**](https://github.com/sfumato-ai/seppia) inference engine on Windows:
engine installation, model downloads from HuggingFace (with mirrors), launching the
OpenAI-compatible `seppia serve` server, and a real-time statistics window.

GUI in English (egui), plus a console mode `--cli`.

> **Important.** The launcher is distributed separately from the engine. seppia itself is a separate
> project, [sfumato-ai/seppia](https://github.com/sfumato-ai/seppia), under its own license (BUSL-1.1);
> the engine and models are **not** part of this repository and are downloaded by the user
> on first run. The launcher codebase is MIT (see [LICENSE](LICENSE)).

## Features

- **One-click engine installation**: seppia.exe; the version is chosen from the GitHub releases
  list (default `v0.7.0`), the already installed version is detected.
- **Native model downloads** (no external downloader): a built-in multi-connection downloader
  (up to 4 connections), resume via `.dl` sidecar files, mirror queue
  (HuggingFace → hf-mirror → ModelScope), file size and sha256 checks, disk space reservation.
- **HF repository file browser**: repository file tree with pagination, selection of any
  `.gguf` shards, shard name normalization (`...-00001-of-0000N.gguf`) during download.
- **Server settings** with short parameter descriptions (host, port, context, KV quant,
  drafter, vision, VRAM/RAM budgets, sampling, etc.). Only parameters supported by the installed
  version are shown (`seppia serve --help-all`); values are stored in `config.ini` and passed to
  the `seppia serve` command line.
- **Statistics window**: background polling of `GET /v1/stats` once per second — decode speed
  (tok/s), TTFT, GPU load, VRAM, KV cache, prefill, speculative decoding, queue, CPU/RAM.
- **Log** with auto-scroll, download progress bar with speed, GPU/engine status.
- The default config is embedded in the exe and created next to it on first run.

## Install & run

1. Download `seppia-launcher.exe` from the [releases](../../releases) (the binary is built
   automatically by GitHub Actions on tag `v*`; or build from source).
2. Run the exe — a `config.ini` with default settings appears next to it
   (tuned for 16 GB VRAM / 64 GB RAM; adjust for your machine).
3. In the GUI: **Install engines** → **Download models** (or pick files in the HF browser)
   → **Start serve**. Statistics — the **Stats** button.

Console mode: `seppia-launcher.exe --cli` (menu items 1–5).

## Build from source

```powershell
cargo build --release        # target binary: target\release\seppia-launcher.exe
.\build.ps1                  # same + updates ./seppia-launcher.exe in the repo root
cargo test --release
```

Requires Rust (stable) and Windows. GUI — egui/eframe 0.29; HTTP — ureq; JSON — serde_json.

## Configuration (`config.ini`)

| Section | Purpose |
| --- | --- |
| `[general]` | mirrors, number of connections, split size, retries, disk space reserve, mirror probe measurements, models directory |
| `[model]` | default model name/repository, paths and reference file sizes (validation of downloads) |
| `[drafter]` | DFlash2-drafter repository and files |
| `[serve]` | `seppia serve` launch parameters (host, port, context, quants, budgets, sampling, server limits) |

The file is looked up next to the exe; if missing, it is created from the embedded template.

## Acknowledgments

- [**seppia**](https://github.com/sfumato-ai/seppia) — the C++20/CUDA inference engine this launcher starts
  (OpenAI-compatible server, chat interface, `/v1/stats` telemetry). seppia license: BUSL-1.1.
- Default model: [Qwen4-35B-A3B GGUF (unsloth)](https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF).
- GPU: NVIDIA RTX 30/40/50 (see seppia system requirements).

## License

The launcher code is [MIT](LICENSE). Third-party components (seppia, models) are distributed
under their own licenses and are not included in this repository.

## Русский

Интерактивный лаунчер для инференс-движка [**seppia**](https://github.com/sfumato-ai/seppia) на Windows:
установка движка, скачивание моделей с HuggingFace (с зеркалами), запуск
OpenAI-совместимого сервера `seppia serve` и окно статистики в реальном времени.

GUI на английском языке (egui), плюс консольный режим `--cli`.

> **Важно.** Лаунчер распространяется отдельно от движка. Сам seppia — отдельный проект
> [sfumato-ai/seppia](https://github.com/sfumato-ai/seppia) со своей лицензией (BUSL-1.1);
> движок и модели **не** входят в состав этого репозитория и скачиваются пользователем
> при первом запуске. Код лаунчера — MIT (см. [LICENSE](LICENSE)).

### Возможности

- **Установка движка одним кликом**: seppia.exe; версия выбирается из списка релизов GitHub
  (по умолчанию `v0.7.0`), определяется уже установленная версия.
- **Скачивание моделей** — встроенное (без внешних загрузчиков): многопоточный загрузчик
  (до 4 соединений), докачка через sidecar-файлы `.dl`, очередь зеркал
  (HuggingFace → hf-mirror → ModelScope), проверка размера и sha256, резерв места на диске.
- **Браузер файлов HF-репозитория**: дерево файлов репозитория с пагинацией, выбор любых
  `.gguf`-шардов, нормализация имён шардов (`...-00001-of-0000N.gguf`) при скачивании.
- **Настройки сервера** с краткими описаниями параметров (хост, порт, контекст, квант KV,
  drafter, vision, бюджеты VRAM/RAM, семплирование и др.). Показываются только параметры,
  которые поддерживает установленная версия (`seppia serve --help-all`); значения хранятся
  в `config.ini` и передаются в командной строке `seppia serve`.
- **Окно статистики**: фоновый опрос `GET /v1/stats` раз в секунду — скорость декода (tok/s),
  TTFT, загрузка GPU, VRAM, KV-кэш, prefill, speculative decoding, очередь, CPU/RAM.
- **Лог** с автоскроллом, прогресс-бар загрузки со скоростью, статус GPU/движка.
- Конфиг по умолчанию встраивается в exe и создаётся рядом с ним при первом запуске.

### Установка и запуск

1. Скачайте `seppia-launcher.exe` из [релизов](../../releases) (бинарник собирается GitHub Actions
   автоматически по тегу `v*`; либо соберите из исходников).
2. Запустите exe — рядом появится `config.ini` с параметрами по умолчанию
   (подготовленными под 16 GB VRAM / 64 GB RAM; правьте под свою машину).
3. В GUI: **Install engines** → **Download models** (или выберите файлы в HF-браузере)
   → **Start serve**. Статистика — кнопка **Stats**.

Консольный режим: `seppia-launcher.exe --cli` (меню 1–5).

### Сборка из исходников

```powershell
cargo build --release        # целевой бинарник: target\release\seppia-launcher.exe
.\build.ps1                  # то же + обновление ./seppia-launcher.exe в корне репозитория
cargo test --release
```

Требуется Rust (stable) и Windows. GUI — egui/eframe 0.29; HTTP — ureq; JSON — serde_json.

### Конфигурация (`config.ini`)

| Секция | Назначение |
| --- | --- |
| `[general]` | зеркала, число соединений, размер сплита, попытки, резерв места на диске, probe-замеры зеркал, каталог моделей |
| `[model]` | имя/репозиторий дефолтной модели, пути и эталонные размеры файлов (валидация скачанного) |
| `[drafter]` | репозиторий и файлы DFlash2-drafter |
| `[serve]` | параметры запуска `seppia serve` (хост, порт, контекст, кванты, бюджеты, семплирование, серверные лимиты) |

Файл ищется рядом с exe; при отсутствии создаётся из встроенного шаблона.

### Благодарности

- [**seppia**](https://github.com/sfumato-ai/seppia) — C++20/CUDA inference engine, который запускает этот лаунчер
  (OpenAI-совместимый сервер, чат-интерфейс, телеметрия `/v1/stats`). Лицензия seppia: BUSL-1.1.
- Модель по умолчанию: [Qwen4-35B-A3B GGUF (unsloth)](https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF).
- GPU: NVIDIA RTX 30/40/50 (см. системные требования seppia).

### Лицензия

Код лаунчера — [MIT](LICENSE). Сторонние компоненты (seppia, модели) распространяются
по своим лицензиям и в репозиторий не включаются.
