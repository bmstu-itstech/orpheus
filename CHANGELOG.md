# Журнал изменений / Changelog

Все заметные изменения проекта фиксируются в этом файле.

Формат основан на [Keep a Changelog](https://keepachangelog.com/ru/1.1.0/), проект следует
[семантическому версионированию](https://semver.org/lang/ru/).

## [Unreleased]

### Added

- **M6 — Timeline** (TL-01…TL-07, TRG-01, S2; ADR 0008): сущность `Timeline` (дорожки
  аудио / медиа / документ / управление / автоматизация, клипы, ключевые кадры linear / step /
  ease / bezier, маркеры hold / jump / loop / stop), 19 команд `timeline.*` с undo, хранение
  `timelines/<stem>.json` (без смены схемы), воспроизведение от MasterClock с планированием
  аудио заранее, cue вида `timeline`, триггер по маркеру, вкладка «Timeline» в UI
  (виртуализированный `TimelineCanvas`, 100 × 1000 клипов при 60 кадр/с), JSON-схема
  `docs/api/timeline.schema.json`.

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
- **UI — Qt 6 / QML через cxx-qt** (ADR 0006, `sd-ui`, `qml/`, `i18n/`): главное окно
  (транспорт, библиотека, Cue List, плеер в стиле AIMP, экраны, инспектор, микшер, строка
  состояния, центр уведомлений), режим Show (SAFE-01), PANIC по удержанию (SAFE-02), Presenter
  View, окна выходов без рамок (VID-02/03), «показать номера мониторов», диалоги (предпроверка,
  плагины, настройки, горячие клавиши, восстановление), перетаскивание файлов (UI-11),
  токены дизайна (UI-01), русский и английский интерфейс (UI-07), режим скриншотов.
- **Мастер первого запуска (UI-13):** язык (переключается сразу), аудиоустройство с тестовым
  сигналом, мониторы с номерами, поиск LibreOffice, создание/открытие проекта или демо-проекта;
  показывается при первом запуске, можно пропустить (`first_run_done` в настройках).
- **Запуск без проекта:** `orpheus` открывает последний проект из настроек
  (`recent_projects`), иначе показывает экран «Открыть или создать проект»; меню
  «Новый проект…», «Открыть проект…», «Открыть недавний», «Открыть демо-проект» (с вопросом о
  несохранённых изменениях). Генератор демо-проекта перенесён в `sd_app::demo`.
- **Командная палитра** (`Ctrl/Cmd+K`): нечёткий поиск по командам меню, действиям
  `ActionRegistry` и cue, навигация стрелками, Enter, Esc.
- **CPU в строке состояния** (SAFE-03): загрузка процессора процессом Orpheus.
- **Перевод сообщений ядра и движков** (ADR 0007, `sd_ui::messages`): ошибки команд,
  тревоги, строки предпроверки и ошибки сервисов показываются на языке интерфейса.
- Язык интерфейса меняется без перезапуска (`QQmlEngine::retranslate`).

### Changed

- Фейдеры, mute и solo микшера сохраняются в проекте: при отпускании фейдера / нажатии
  кнопки UI отправляет `bus.update` (шаг Undo, признак несохранённых изменений); во время
  перемещения звук меняется сразу (`bus.gain`). В режиме Show изменения применяются, но не
  записываются в проект (SAFE-01). Формат проекта не изменился.
- Предпроверка PRE-03 выбирает монитор так же, как окна выходов: `device_id` → имя выхода →
  позиция (выход N → монитор N); выходы в режиме `--windowed-outputs` считаются
  подключёнными. Окна выходов тоже учитывают имя выхода.
- `orpheus --headless` по-прежнему требует путь к проекту.


[Unreleased]: https://github.com/orpheus-show/orpheus/commits/main
