# Orpheus

**Orpheus** — открытый кроссплатформенный пульт управления шоу и мероприятиями: музыка,
видео на несколько экранов, презентации (PDF/PPTX) и cue-листы в одном приложении, которым
может уверенно пользоваться даже оператор-новичок. Ядро на Rust, интерфейс на Qt 6 / QML.

> **English summary.** Orpheus is an open-source show controller for events, conferences and
> concerts: audio playlists with fades, multi-screen video, PDF/PPTX presentations with a
> presenter view, QLab-style cue lists, boards and timelines, OSC/MIDI/HTTP control and a
> plugin system (Lua scripts + external processes over JSON-RPC). Rust core, Qt 6/QML UI,
> Windows/macOS/Linux, GPL-3.0-or-later. **Status: pre-alpha (M0/M1) — not usable for shows
> yet.** The specification (Russian) is in [`ORPHEUS_SPEC.md`](ORPHEUS_SPEC.md).

## Статус

**Pre-alpha, этапы M0/M1** (см. дорожную карту, §20 ТЗ). Готово: workspace, модель данных
`sd-model`, ядро `sd-core` (команды, события, Undo/Redo, Jobs, реестры), автоматизация
`cargo xtask`, CI. Звук, видео, документы и интерфейс — в работе. Для проведения мероприятий
пока **непригоден**.

## Возможности (цель релизов 0.1 / 1.0)

- **Аудио:** плейлисты и очередь уровня AIMP, fade/crossfade, шины, нормализация, индикаторы,
  горячая замена звуковых карт, устойчивость к сбоям устройств.
- **Экраны и видео:** несколько выходов/проекторов, слои, подготовка (arm) для мгновенного
  старта, аппаратное декодирование (libmpv), blackout/freeze/тест-таблица.
- **Документы:** PDF (PDFium) и PPTX (через LibreOffice → PDF), режим докладчика с заметками,
  поддержка кликеров.
- **Cue List, Board, Timeline, Show Runner:** GO, режимы продолжения, Chase для прыжка в
  середину шоу, предпроверка, безопасный режим Show.
- **Управление:** OSC, MIDI, HTTP/WebSocket API, веб-пульт, горячие клавиши.
- **Плагины:** Luau-скрипты в песочнице и внешние процессы (любой язык) по JSON-RPC 2.0.
- **Офлайн и приватность:** без телеметрии, обновления только по явной команде.

Ключевые сценарии S1–S6 (собрание, концерт, конференция, репетиция, отказ оборудования,
перенос проекта) описаны в §3.2 ТЗ и в [руководстве пользователя](docs/book/src/SUMMARY.md).

## Быстрый старт (сборка из исходников)

```bash
git clone https://github.com/orpheus-show/orpheus.git
cd orpheus
scripts/build.sh            # macOS / Linux: bootstrap → build → run
```

Без аргументов приложение откроет демо-шоу: при первом запуске оно создаётся в
`target/demo/Demo.sdshow` (тоновые WAV, плейлист, Cue List; тестовое видео — если есть
`ffmpeg`). Свой проект: `scripts/build.sh -- путь/к/проекту.sdshow`. Полезные флаги
приложения: `--windowed-outputs` (окна выходов обычными окнами — удобно с одним монитором),
`--lang ru|en`, `--headless` (без окна, управление по OSC/MIDI/HTTP).

```powershell
.\scripts\build.ps1         # Windows (PowerShell)
```

Для разработчиков то же самое через `cargo xtask`:

| Команда | Что делает |
|---|---|
| `cargo xtask bootstrap [--yes]` | Проверяет зависимости и подсказывает, как установить недостающее. Без `--yes` ничего не устанавливает. |
| `cargo xtask build [--release]` | Сборка |
| `cargo xtask run [-- аргументы]` | Запуск приложения (`sd-app`); без пути к проекту — демо-шоу |
| `cargo xtask demo [--force]` | (Пере)создать демо-шоу в `target/demo/Demo.sdshow` |
| `cargo xtask test` | Все тесты workspace |
| `cargo xtask check [--strict]` | fmt, clippy `-D warnings`, тесты, check-deps, cargo-deny, cargo-audit, qmllint |
| `cargo xtask check-deps` | Проверка правил зависимостей между модулями (§8.8) |
| `cargo xtask gen-schemas` | Генерация JSON-схем API в `docs/api/` |
| `cargo xtask package` | Release-сборка в `dist/orpheus-<версия>-<платформа>/`: macOS — `Orpheus.app` + `.dmg`; Linux — AppDir + `.tar.gz`; Windows — windeployqt + установщик Inno Setup + zip |
| `cargo xtask install [--user]` | Собрать пакет и **установить** (см. ниже) |
| `cargo xtask icons` | Пересоздать PNG/ICO/ICNS из `assets/icons/orpheus-1024.png` |

## Установка и запуск одним кликом

```bash
cargo xtask install            # собрать и установить
```

| ОС | Что делает `cargo xtask install` | Запуск | Статус проверки |
|---|---|---|---|
| macOS | Собирает `Orpheus.app` (Qt внутри, ad-hoc подпись) и копирует в `/Applications` (`--user` — в `~/Applications`; чужой `Orpheus.app` с другим bundle id не перезаписывается) | Launchpad / Spotlight / Finder; `open -a Orpheus` | проверено на macOS arm64 (`--user`) |
| Linux | Копирует бинарники в `~/.local/bin`, `orpheus.desktop`, иконки hicolor и mime-тип `.sdshow` в `~/.local/share` — пункт появляется в меню приложений | меню приложений | **не проверено** (нет Linux-машины) |
| Windows | Запускает установщик Inno Setup (`/SILENT /CURRENTUSER`), если он собран; иначе копирует в `%LOCALAPPDATA%\Programs\Orpheus` и добавляет ярлык в «Пуск» | меню «Пуск» | **не проверено** (нет Windows-машины) |

Готовые артефакты без установки: `cargo xtask package` → `dist/orpheus-<версия>-<платформа>.dmg`
(перетащить `Orpheus.app` на `Applications`), `….tar.gz` (Linux), `orpheus-<версия>-setup.exe`
и `.zip` (Windows). Без подписи Apple/Microsoft ОС покажет предупреждение: macOS — правый клик →
«Открыть» (или `xattr -dr com.apple.quarantine /Applications/Orpheus.app` для скачанной копии).
Иконка приложения — `assets/icons/`. Ассоциация `.sdshow` объявлена на всех ОС, но проект —
это *папка* `<имя>.sdshow`; двойной клик в Finder/файловом менеджере открывает его только если
ОС считает такую папку документом (macOS — да, объявлен package-тип; Windows/Linux — нет).
На macOS файл приходит событием `QFileOpenEvent`, а не аргументом командной строки — оно в
приложении пока не обработано (используйте `File → Open` или `orpheus <путь>`).

## Предварительные требования (BLD-04)

Rust ставится через [rustup](https://rustup.rs); версия зафиксирована в
`rust-toolchain.toml` и подтянется автоматически. `cargo xtask bootstrap` проверит всё ниже и
напишет, чего не хватает.

| ОС | Компилятор и инструменты | Qt 6, libmpv и прочее |
|---|---|---|
| **Windows 10 22H2 / 11 (x64)** | [Visual Studio 2022 Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) с нагрузкой «Desktop development with C++» (`winget install Microsoft.VisualStudio.2022.BuildTools`); `winget install Rustlang.Rustup Kitware.CMake Ninja-build.Ninja` | Qt 6 (MSVC 2022 64-bit) — онлайн-установщик Qt или `pip install aqtinstall` + `aqt install-qt windows desktop 6.8.3 win64_msvc2022_64`; затем `QMAKE` → путь к `qmake.exe`. libmpv — архив `mpv-dev-x86_64` → `third_party\mpv\windows-x64\` |
| **macOS 12+ (arm64 / x64)** | Xcode Command Line Tools: `xcode-select --install`; [Homebrew](https://brew.sh) | `brew install qt mpv cmake ninja pkgconf` |
| **Ubuntu 22.04 / 24.04, Debian 12** | `sudo apt install build-essential cmake ninja-build pkg-config libasound2-dev` | `sudo apt install qt6-base-dev qt6-base-dev-tools qt6-declarative-dev qt6-declarative-dev-tools libmpv-dev` (в Ubuntu 22.04 Qt 6.2 — для новее используйте aqtinstall) |
| **Fedora** | `sudo dnf install gcc-c++ cmake ninja-build pkgconf-pkg-config alsa-lib-devel` | `sudo dnf install qt6-qtbase-devel qt6-qtdeclarative-devel mpv-devel` (имя пакета/репозиторий mpv зависит от версии Fedora; может понадобиться RPM Fusion) |

Общее для всех ОС:

- **PDFium** — готовые бинарники [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries)
  в `third_party/pdfium/<платформа>/` (например, `macos-arm64`, `windows-x64`, `linux-x64`);
  скачиваются скриптом `sd-docs` через `cargo xtask bootstrap --yes`, когда он появится.
- **LibreOffice** (необязательно) — только для импорта PPTX; приложение его не поставляет.
- **cargo-deny, cargo-audit** (для контрибьюторов): `cargo install --locked cargo-deny cargo-audit`.

> **macOS, Apple Silicon:** если у вас одновременно есть Qt в `/usr/local` (x86_64, старый
> Homebrew) и в `/opt/homebrew` (arm64), сборка может подхватить не ту архитектуру.
> `cargo xtask …` и `scripts/build.sh` сами выбирают нативный `/opt/homebrew` Qt. Для
> «голых» `cargo build/run/test` укажите его явно:
> `export QMAKE=/opt/homebrew/opt/qt/bin/qmake6`.

## Структура репозитория

```
crates/        Rust-модули: sd-model, sd-core, sd-storage, sd-engine, sd-audio, sd-video,
               sd-docs, sd-io-control, sd-plugin-api, sd-plugin-host, sd-ui, sd-app, sd-cli
qml/           QML-интерфейс (компоненты, страницы, темы)
plugins/       встроенные плагины и примеры
sdk/           SDK для плагинов (схемы, Python, TypeScript)
xtask/         cargo xtask: bootstrap | build | run | test | check | check-deps | gen-schemas | package
scripts/       обёртки build.sh / build.ps1 / bootstrap.*
packaging/     установщики: windows/, macos/, linux/
assets/        иконки, шрифты, тест-паттерны (только небольшие файлы)
tests/         интеграционные тесты, «золотые» файлы проектов
docs/          ADR, схемы API, руководство (mdBook), эталонное железо, трассировка требований
```

Правила зависимостей между crate'ами (§8.8) проверяются автоматически
(`cargo xtask check-deps`); у каждого crate есть свой `README.md`.

## Документация

- [ORPHEUS_SPEC.md](ORPHEUS_SPEC.md) — техническое задание (источник требований `ID`).
- [docs/adr/](docs/adr/) — архитектурные решения (ADR).
- [docs/book/](docs/book/src/SUMMARY.md) — руководство пользователя и разработчика плагинов (mdBook, черновик).
- [docs/traceability.md](docs/traceability.md) — требование → код → тест.
- [docs/reference-hardware.md](docs/reference-hardware.md) — эталонное железо для проверки NFR.
- [docs/release-checklist.md](docs/release-checklist.md) — чек-лист релиза.
- [packaging/portable/README.md](packaging/portable/README.md) — однофайловый запуск с флешки, пути данных и сборка для каждой ОС.
- [CONTRIBUTING.md](CONTRIBUTING.md) · [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) ·
  [SECURITY.md](SECURITY.md) · [CHANGELOG.md](CHANGELOG.md)

## Лицензия

Orpheus распространяется по лицензии **GPL-3.0-or-later** (см. [LICENSE](LICENSE)).
Сторонние компоненты и их лицензии — в [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
