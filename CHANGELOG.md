# Журнал изменений / Changelog

Все заметные изменения проекта фиксируются в этом файле.

Формат основан на [Keep a Changelog](https://keepachangelog.com/ru/1.1.0/), проект следует
[семантическому версионированию](https://semver.org/lang/ru/).

## [Unreleased]

### Added

- **M0 — основание.** Cargo workspace (REP-01) с crate'ами `sd-model`, `sd-core`,
  `sd-storage`, `sd-engine`, `sd-audio`, `sd-video`, `sd-docs`, `sd-io-control`,
  `sd-plugin-api`, `sd-plugin-host`, `sd-ui`, `sd-app`, `sd-cli`; `rust-toolchain.toml`,
  rustfmt/clippy-настройки, общие линты workspace (QA-02).
- **M0 — xtask** (BLD-01/02): `cargo xtask bootstrap | build | run | test | check |
  check-deps | gen-schemas | package`; `check-deps` проверяет правила зависимостей §8.8.
- **M0 — обёртки** `scripts/build.sh`, `scripts/build.ps1`, `scripts/bootstrap.*` (BLD-03).
- **M0 — CI** (BLD-10/11, QA-01): GitHub Actions — матрица Windows x64, macOS arm64/x64,
  Ubuntu 22.04/24.04; fmt, clippy, тесты, check-deps, cargo-deny, cargo-audit; релиз по тегу
  с SHA-256 и SBOM (CycloneDX); шаблоны issue/PR, CODEOWNERS (заготовка), Dependabot.
- **M0 — лицензии и сообщество:** `LICENSE` (GPL-3.0), `THIRD_PARTY_NOTICES.md`, `deny.toml`,
  `README.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md` (SEC-04, DOCS-01).
- **M0 — документация:** ADR 0001–0005, шаблон ADR (DOCS-02), `docs/reference-hardware.md`,
  `docs/traceability.md` (QA-03), `docs/release-checklist.md`, каркас mdBook, README crate'ов
  (REP-02).
- **M1 — `sd-model`:** типизированные ID (UUID v7), время в целых микросекундах (CLK-01),
  сущности проекта, cue и последовательности, команды `{id, source, ts, payload}` с
  классификацией Edit/Runtime (ARC-10/11), события и типизированные ошибки (ARC-14/15),
  сохранение неизвестных полей (DAT-04), валидация документа.
- **M1 — `sd-core`:** ядро с единственным писателем и неизменяемыми снимками `Arc<Document>`
  (ARC-12/13), шина событий, Undo/Redo глубиной 200 с группировкой (ARC-17), правила режима
  Show (SAFE-01), фоновые Jobs с прогрессом и отменой (NFR-14), реестры расширений (§8.6),
  канал телеметрии «последнее значение побеждает» (ARC-14), traits движков
  `AudioEngine`/`VideoEngine`/`DocumentEngine`, `TimeSource` (CLK-02).

[Unreleased]: https://github.com/orpheus-show/orpheus/commits/main
