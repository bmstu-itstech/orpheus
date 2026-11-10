# sd-app

Главный бинарник Orpheus (`orpheus`) и **корень композиции** (§8.8, правило 5): создаёт ядро,
движки, хранилище, протоколы управления, хост плагинов и UI и связывает их.

## Запуск

```sh
export QMAKE=/opt/homebrew/opt/qt/bin/qmake6        # macOS arm64 (xtask/build.sh делают это сами)
cargo run -p sd-app --                              # Qt UI: последний проект / мастер / экран «открыть или создать»
cargo run -p sd-app -- <project.sdshow>             # Qt UI с этим проектом
cargo run -p sd-app -- <project.sdshow> --headless  # консоль: go stop panic pause resume next prev save quit
```

Опции: `--osc --midi --http` (поверхности управления), `--no-audio`, `--recover`
(восстановить несохранённое без вопроса; в UI иначе показывается диалог), `--safe-mode`
(плагины выключены), `--lang ru|en`, `--windowed-outputs` (выходы обычными окнами — для
разработки на одном мониторе), `--screenshot <file.png> [--screenshot-view main|player|
screens|inspector|show|presenter|preshow|alerts|perf|palette|wizard[-audio|-displays|-office|-project]|welcome]`
(снимок окна через ~1,5 с и выход; в этом режиме настройки не меняются).

Без пути к проекту UI открывает последний проект из `settings.toml` (`recent_projects`);
при первом запуске (`first_run_done = false`) сначала показывается мастер (UI-13); если
открыть нечего — экран «Открыть или создать проект». «Файл → Новый/Открыть/Недавний»
завершают фазу текущего проекта, и цикл в `main.rs::run_ui` открывает выбранный.

## Ответственность

- Разбор аргументов, логи (OBS-01), crash-hook (OBS-03).
- `AppRuntime`: проект (блокировка, восстановление, журнал, автосохранение), `Core` +
  `CoreHandle` с `ShowRunner`, движки (`sd-audio`, `sd-video`, `sd-docs`), выход OSC/MIDI,
  хост плагинов, поверхности управления.
- UI-режим (`main.rs::run_ui`): `SdVideoEngine` с `sd_ui::output_sink()` вместо `NullVideo`,
  общий `TelemetryHub` (метры, позиции плееров через `ShowRunner::set_telemetry`),
  `engine.outputs_handle()` → UI, `AppServices` → UI.
- `shell::AppShell` — `sd_ui::ShellServices` (без проекта): настройки, недавние проекты,
  новый проект, демо-проект (`demo`), тестовый сигнал мастера, поиск LibreOffice.
- `ui_services::AppServices` — реализация `sd_ui::UiServices`: импорт (зонд `sd-audio` /
  `sd-video`, тип по расширению, путь по DAT-05), страницы и заметки документов (второй
  `DocsEngine` над тем же кэшем проекта), сохранение, предпроверка (`sd_engine::preshow` +
  факты о дисплеях от Qt), статусы плагинов, аудиоустройства, настройки, клавиши
  (`MappingResolver::with_defaults` + антидребезг кликера DOC-32), восстановление.

## Публичный API (lib)

`AppRuntime::{open, open_with_video, save, recover_now, start_surfaces, shutdown}`,
`RuntimeOptions { telemetry, … }`, `AppRuntime::recovery_pending`,
`ui_services::AppServices::{new, take_runtime}`, `offline`, `diagnostics`.

## Потоки

Ядро — свой поток (`CoreHandle`); UI — главный поток процесса (Qt), см. `crates/sd-ui/README.md`;
видео — поток рендера на экран; аудио — callback cpal; автосохранение — свой поток.
После выхода из UI `AppServices::take_runtime()` возвращает `AppRuntime` для штатного
`shutdown()`.

## Чего здесь быть не должно

Бизнес-логики и алгоритмов — только «проводка»; платформенного кода вне `platform/*`.

## Тесты

```sh
cargo test -p sd-app        # runtime, плагины, рендер, AppServices (импорт, клавиши, сохранение)
```
