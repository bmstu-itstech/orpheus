<div align="center">

<img src="assets/icons/orpheus-128.png" alt="Orpheus" width="96" height="96">

# Orpheus

**Открытый кроссплатформенный пульт управления шоу и мероприятиями**

Аудио, многоэкранное видео до 4K, презентации PDF/PPTX, Cue List, Board, Timeline и веб-пульт с телефона — в одном приложении на **Rust** + **Qt 6 / QML**.

[![Version](https://img.shields.io/badge/release-v1.0.0--beta.1-blue)](https://github.com/bmstu-itstech/orpheus/releases)
[![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0--or--later-green)](LICENSE)
[![Platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux%20(x64%20%2F%20ARM64)-informational)](#скачать-и-установить)

</div>

> **English summary.** Orpheus is an open-source show controller for live events, conferences, and concerts: multi-playlist audio with mixer/EQ/ducking, multi-screen video up to 4K, PDF/PPTX presentations with presenter view, QLab-style cue lists, 2D boards, timelines, phone remote over local Wi-Fi, OSC/MIDI/HTTP control, and a Luau + JSON-RPC plugin system. Built with Rust and Qt 6/QML for Windows, macOS, and Linux (x64 & ARM64), licensed under GPL-3.0-or-later. **Current status: Public Beta (`1.0.0-beta.1`).**

---

## Возможности

- **Аудиоплеер и микшер:** плейлисты и очередь, кроссфейды, шины с индикаторами уровня и спектрометром, 10-полосный графический эквалайзер, сайдчейн-дакинг, нормализация LUFS, лимитер на Master и устойчивость к горячему отключению звуковых карт.
- **Экраны и видео (до 4K):** независимые экраны и проекторы, слои с переходами и трансформациями, предзагрузка (arm), синхронизация звука видео через шины микшера, Blackout / Freeze / тест-таблица.
- **Презентации (PDF и PPTX):** режим докладчика с заметками и следующим слайдом, поддержка кликеров, фоновая подготовка PPTX и обновление слайдов прямо во время показа.
- **Cue List, Board и Timeline:** последовательный запуск шоу по кнопке `GO`, 2D-сетка слоёв и колонок (Board), таймлайн, безопасный режим Show и прыжок в любую точку шоу (Chase).
- **Пульт на телефоне и внешнее управление:** управление с телефона по локальной сети через QR-код (без интернета), а также OSC, MIDI, HTTP/WebSocket API и горячие клавиши.
- **Плагины:** встроенные скрипты на Luau (с горячей перезагрузкой) и внешние процессы на Python/TypeScript/любом языке по JSON-RPC 2.0 (включая встроенный каталог Яндекс Музыки и таймеры).
- **Офлайн и приватность:** вся работа и медиа проекта хранятся локально в папке `<имя>.sdshow`, никакой телеметрии.

---

## Скачать и установить

Готовые сборки для **x86_64** и **ARM64** доступны на странице [**GitHub Releases**](https://github.com/bmstu-itstech/orpheus/releases).

Для каждой ОС доступны два варианта — оба представляют собой **один файл**:
- **Установка** — классическая установка в систему (приложение появляется в меню «Пуск» / Launchpad / меню приложений).
- **Portable** — один самодостаточный исполняемый файл без установки; настройки и проекты хранятся рядом в папке `OrpheusData/` (удобно носить на флешке).

| ОС | Архитектура | Установка (в список приложений) | Portable (1 файл без установки) |
|---|---|---|---|
| **Windows 10/11** | x64 / ARM64 | `Orpheus-1.0.0-beta.1-windows-<arch>-setup.exe` | `Orpheus-1.0.0-beta.1-windows-<arch>-portable.exe` |
| **macOS 12+** | Apple Silicon (ARM64) / Intel (x64) | `Orpheus-1.0.0-beta.1-macos-<arch>.dmg` | `Orpheus-1.0.0-beta.1-macos-universal-portable` |
| **Linux** | x64 / ARM64 | `Orpheus-1.0.0-beta.1-linux-<arch>.deb` *(Debian/Ubuntu)*<br>`Orpheus-1.0.0-beta.1-linux-<arch>.tar.gz` *(с `install.sh`)* | `Orpheus-1.0.0-beta.1-linux-<arch>-portable` |

> **Бета-сборки не подписаны коммерческим сертификатом:**
> - **macOS:** при первом запуске откройте через *правый клик → Открыть*, либо выполните `xattr -dr com.apple.quarantine /Applications/Orpheus.app` (или путь к portable-файлу).
> - **Windows:** в окне SmartScreen нажмите *«Подробнее» → «Выполнить в любом случае»*.
> - **Linux:** для portable-файла сделайте `chmod +x Orpheus-*-portable` и запустите его; для `.deb` — `sudo apt install ./Orpheus-*.deb`.

Для воспроизведения видео, PDF и PPTX в установленной версии используются системные `ffmpeg`, `poppler-utils` и (опционально для PPTX) `LibreOffice` — если они установлены в системе, Orpheus подхватит их автоматически.

---

## Быстрый старт (сборка из исходников одной командой)

Если готовый релиз не подошёл под вашу версию Linux, macOS или Windows, приложение можно собрать и установить (или собрать в один portable-файл) одной командой:

### macOS и Linux

```bash
git clone https://github.com/bmstu-itstech/orpheus.git
cd orpheus

# Вариант 1: собрать и установить в систему (список приложений)
./scripts/build.sh --install

# Вариант 2: собрать один самодостаточный portable-файл в dist/
./scripts/build.sh --portable

# Вариант 3: просто собрать и сразу запустить с демо-шоу
./scripts/build.sh --release
```

### Windows (PowerShell)

```powershell
git clone https://github.com/bmstu-itstech/orpheus.git
cd orpheus

# Вариант 1: собрать и установить в систему (меню «Пуск» / Inno Setup)
.\scripts\build.ps1 -Install

# Вариант 2: собрать один самодостаточный portable .exe в dist\
.\scripts\build.ps1 -Portable

# Вариант 3: просто собрать и сразу запустить с демо-шоу
.\scripts\build.ps1 -Release
```

<details>
<summary><strong>Зависимости для сборки из исходников (развернуть)</strong></summary>

Установите [Rust](https://rustup.rs) (версия подтянется автоматически из `rust-toolchain.toml`). Для сборки `--portable` также понадобятся **Go 1.24+** и **Python 3.9+**.

| ОС | Команда установки зависимостей |
|---|---|
| **macOS (arm64 / x64)** | `xcode-select --install`<br>`brew install qt ffmpeg poppler cmake ninja pkgconf` *(+ `brew install go` для `--portable`)* |
| **Ubuntu / Debian** | `sudo apt install build-essential cmake ninja-build pkg-config libasound2-dev qt6-base-dev qt6-base-dev-tools qt6-declarative-dev qt6-declarative-dev-tools ffmpeg poppler-utils` |
| **Fedora** | `sudo dnf install gcc-c++ cmake ninja-build pkgconf-pkg-config alsa-lib-devel qt6-qtbase-devel qt6-qtdeclarative-devel ffmpeg poppler-utils` |
| **Windows 10/11 (x64 / ARM64)** | Visual Studio 2022 Build Tools (C++), CMake, Ninja, Qt 6 (`aqt install-qt windows desktop 6.8.3 win64_msvc2022_64` и переменная `QMAKE`), FFmpeg; для установщика — Inno Setup 6 |

Проверить окружение перед сборкой можно командой `cargo xtask bootstrap`.

</details>

---

## Полезные флаги запуска

- `orpheus путь/к/проекту.sdshow` — открыть конкретный проект (без аргументов при запуске через `scripts/build.sh` открывается демо-шоу).
- `--windowed-outputs` — открывать экраны вывода как обычные окна (удобно для работы на одном мониторе).
- `--lang ru|en` — принудительно выбрать язык интерфейса.
- `--headless` — запуск без окна (управление по OSC / MIDI / HTTP).

---

## Документация и участие в разработке

- [Руководство пользователя и разработчика плагинов](docs/book/src/SUMMARY.md)
- [Архитектурные решения (ADR)](docs/adr/) и [JSON-схемы API](docs/api/)
- [Подробности о portable-режиме](packaging/portable/README.md)
- [История изменений (CHANGELOG)](CHANGELOG.md)
- [Участие в разработке](CONTRIBUTING.md) · [Безопасность](SECURITY.md) · [Кодекс поведения](CODE_OF_CONDUCT.md)

## Лицензия

Orpheus распространяется под лицензией **GPL-3.0-or-later** ([LICENSE](LICENSE)). Сторонние компоненты и их лицензии перечислены в [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
