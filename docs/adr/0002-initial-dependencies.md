# 0002. Initial dependencies

- **Статус:** Accepted
- **Дата:** 2026-11-10
- **Связанные требования:** §7.1, §7.3, §18.5, ARC-10, ARC-13, ARC-16, ARC-17, OBS-01, QA-02

## Контекст

§7.3 требует ADR для каждой зависимости: зачем, лицензия, альтернативы, размер, поддержка.
Этот ADR фиксирует зависимости, объявленные в `[workspace.dependencies]` корневого
`Cargo.toml` на этапах M0/M1 (используются `sd-model`, `sd-core`, `xtask`). Зависимости
движков (cpal, symphonia, libmpv, pdfium-render, mlua, tokio и т. д.) оформляются
отдельными ADR по итогам спайков.

Все перечисленные crate'ы — с crates.io, без `unsafe` в публичном API, активно
поддерживаются и совместимы с GPL-3.0-or-later. Лицензии проверены по `Cargo.toml`
опубликованных версий и контролируются `cargo deny check licenses` (`deny.toml`).

## Решение

| Crate | Версия (req) | Назначение в Orpheus | Лицензия | Альтернативы и почему нет |
|---|---|---|---|---|
| `serde` (+`derive`, `rc`) | 1.0.228 | Сериализация команд, событий и документа (ARC-10); `rc` — для `Arc<T>`-частей документа | MIT OR Apache-2.0 | Де-факто стандарт; ручная сериализация нецелесообразна |
| `serde_json` | 1.0.145 | Формат проекта (JSON, §10), неизвестные поля `Extra` (DAT-04), JSON-RPC плагинов | MIT OR Apache-2.0 | `simd-json` — быстрее, но сложнее и `unsafe`; скорость не узкое место |
| `schemars` | 1.2 | JSON-схемы из типов команд/событий — единый источник правды для API, SDK и документации (ARC-16) | MIT | Ручные схемы расходятся с кодом; `typify` решает обратную задачу |
| `uuid` (+`v7`, `serde`) | 1.18 | Идентификаторы сущностей; v7 сортируется по времени — стабильные диффы и порядок в git | Apache-2.0 OR MIT | `ulid` — аналог, но UUID — стандарт (RFC 9562) и понятнее внешним инструментам |
| `thiserror` | 2.0 | Типизированные ошибки в библиотечных crate'ах (ARC-15, Прил. D.5) | MIT OR Apache-2.0 | Ручные `impl Error` — шаблонный код |
| `anyhow` | 1.0 | Ошибки на границе приложения (`sd-app`, `sd-cli`, `xtask`) | MIT OR Apache-2.0 | `eyre` — аналог; anyhow проще и распространённее |
| `tracing` | 0.1.41 | Структурные логи и спаны (OBS-01) | MIT | `log` — без структурных полей и спанов |
| `tracing-subscriber` (+`env-filter`) | 0.3.20 | Вывод логов, фильтры по модулям (OBS-01); ротация файлов — отдельным ADR | MIT | `env_logger` — только для `log` |
| `proptest` (dev) | 1.7 | Property-тесты инвариантов: «применить + откатить = исходное» (§19.1) | MIT OR Apache-2.0 | `quickcheck` — слабее shrinking и стратегии |
| `arc-swap` | 1.7 | Публикация неизменяемых снимков `Arc<Document>` читателям без блокировок (ARC-13) | MIT OR Apache-2.0 | `RwLock<Arc<_>>` — блокировки на чтение; `left-right` — сложнее |
| `crossbeam-channel` | 0.5.15 | Очередь команд к потоку ядра, шина событий, ответы на запросы (ARC-12/14) | MIT OR Apache-2.0 | `std::sync::mpsc` — нет `select!` и MPMC-получателей; `flume` — аналог, crossbeam зрелее |

Размер: все crate'ы небольшие или уже стандартны в экосистеме; `proptest` — только
dev-зависимость. `xtask` намеренно использует лишь `anyhow` и `serde_json`.

## Дополнение от 2026-11-10: зависимости модулей M2–M7

Добавлены при реализации crate'ов; лицензии проверены на совместимость с GPL-3.0-or-later
(все — в allow-list `deny.toml`). Версии выбраны с учётом MSRV 1.85 (некоторые новые мажоры
требуют Rust ≥ 1.87/1.88 — оставлены предыдущие).

| Crate | Версия | Где | Зачем | Лицензия |
|---|---|---|---|---|
| `cpal` | 0.18 | sd-audio | Аудио ввод-вывод (AUD-60/61) | Apache-2.0 |
| `symphonia` | 0.6 | sd-audio | Декодирование MP3/AAC/FLAC/WAV/OGG/ALAC/AIFF (AUD-01) | MPL-2.0 |
| `rubato` | 4.0 | sd-audio | Ресемплинг (AUD-04); 5.x требует Rust 1.87 | MIT OR Apache-2.0 |
| `rtrb` | 0.4 | sd-audio | Lock-free SPSC очереди RT ↔ управление (RT-01/02) | MIT OR Apache-2.0 |
| `pdfium-render` | 0.9.5 | sd-docs | PDF через PDFium, динамическая загрузка (DOC-10) | MIT OR Apache-2.0 |
| `zip` | 7.3 | sd-docs, sd-plugin-host | PPTX-заметки, архивы `.sdplugin` | MIT |
| `quick-xml` | 0.41 | sd-docs | XML заметок PPTX (DOC-21) | MIT |
| `sha2` | 0.10 / 0.11 | sd-storage, sd-docs | SHA-256 для relink и ключей кэша (DAT-06/09, DOC-05) | MIT OR Apache-2.0 |
| `directories` | 6.0 | sd-storage | Каталоги конфигурации ОС (DAT-10); тянет `option-ext` (MPL-2.0) | MIT OR Apache-2.0 |
| `toml` | 1.2 | sd-storage, sd-plugin-api | `settings.toml`, `plugin.toml` | MIT OR Apache-2.0 |
| `clap` | 4.6 | sd-cli | Разбор аргументов CLI | MIT OR Apache-2.0 |
| `rosc` | 0.11 | sd-io-control | OSC (CTL-10..12) | MIT OR Apache-2.0 |
| `midir` | 0.11 | sd-io-control | MIDI (CTL-20..22); на Linux нужен `libasound2-dev` | MIT |
| `axum` | 0.8 | sd-io-control | HTTP/WS API (CTL-30/31) | MIT |
| `tokio` | 1.x | sd-io-control | Асинхронный рантайм сетевых служб | MIT |
| `tower-http` | 0.7 | sd-io-control | CORS (CTL-32) | MIT |
| `mlua` (+Luau) | 0.11 | sd-plugin-host | Скрипт-плагины в песочнице (PLG-02); 0.12 требует Rust 1.88 | MIT |
| `semver` | 1.0 | sd-plugin-api | Версии плагинов (PLG-20/31) | MIT OR Apache-2.0 |
| `image` | 0.25 | sd-video | Декодирование PNG/JPEG/WebP/BMP/GIF (VID-22) | MIT OR Apache-2.0 |
| `rayon` | 1.12 | sd-video | Параллельный CPU-компоновщик (≈5× ускорение) | MIT OR Apache-2.0 |
| `font8x8` | 0.3 | sd-video | Текст тест-таблицы (VID-05) | MIT |
| `cxx`, `cxx-qt`, `cxx-qt-lib`, `cxx-qt-build` | 1.0 / 0.10 | sd-ui | Мост Rust↔Qt/QML (ADR-0006) | MIT OR Apache-2.0 |
| `tempfile`, `reqwest`, `tokio-tungstenite`, `futures-util` | — | dev | Тесты | MIT / Apache-2.0 |

Внешние программы, вызываемые как отдельные процессы (не линкуются): `ffmpeg`/`ffprobe`
(sd-video), `soffice` (sd-docs). PDFium загружается динамически и не поставляется в
репозитории.

## Последствия

- Любая **новая** зависимость — новый ADR (или дополнение к этому с датой и обоснованием).
- Обновления версий приходят через Dependabot и проходят cargo-deny/cargo-audit в CI.
- Дубликаты версий в дереве — предупреждение (`multiple-versions = "warn"`).

## Ссылки

- `Cargo.toml` → `[workspace.dependencies]`; `deny.toml`; ORPHEUS_SPEC.md §7.3, §18.5.
