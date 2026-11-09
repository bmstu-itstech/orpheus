# sd-ui

Интерфейс Orpheus на Qt 6 / QML через **cxx-qt 0.10** (ADR [0006](../../docs/adr/0006-ui-cxx-qt.md)).
QML-файлы лежат в корневом `qml/`, переводы — в `i18n/`.

> Статус: **P0 реализован на macOS arm64** (главное окно, режим Show, Presenter View, окна
> выходов, клавиатура, диалоги). Windows/Linux не проверены. Мастер первого запуска (UI-13)
> и командная палитра (P1) — не сделаны.

## Ответственность

- Главное окно (§17.2): транспорт (GO, пауза, стоп, PANIC с удержанием, «Далее», часы,
  Edit|SHOW, режим запуска), библиотека (группы, поиск, импорт перетаскиванием), Cue List
  (CUE-11..15), плеер в стиле AIMP (AUD-12/13/14/20/21), экраны (VID-05/06), инспектор
  (CUE-14), микшер (AUD-52), строка состояния (SAFE-03), уведомления (UI-16).
- Режим Show (§17.3, SAFE-01), Presenter View (DOC-20/21/23/24/31), окна выходов
  (VID-02/03), «показать номера мониторов».
- Только рисует и пересылает команды (P-4, D.1 п. 9): любое действие — `sd_model::Command`
  через `CoreHandle`; ничего не меняет напрямую.

## Публичный API (для `sd-app`)

```rust
let sink = sd_ui::output_sink();                 // Arc<dyn OutputSink> → SdVideoEngine::new(cfg, sink)
let code = sd_ui::run(sd_ui::UiContext {
    core,                                        // sd_core::CoreHandle
    telemetry,                                   // Arc<TelemetryHub> (метры, позиции плееров)
    video_outputs: Some(engine.outputs_handle()),// присутствие/размер выходов, превью
    services: Arc::new(app_services),            // impl sd_ui::UiServices (см. ниже)
    options: sd_ui::UiOptions { screenshot, screenshot_view, windowed_outputs, language, project_path },
});
```

`trait UiServices` (реализует `sd-app`, все методы могут блокировать — вызываются только из
фоновых потоков): `import_files`, `page_image`, `doc_summary`, `save`, `preshow`, `plugins`,
`audio_devices`, `settings`/`set_settings`, `resolve_key` (маппинги CTL-40 + профили по
умолчанию), `warnings`, `recovery`/`recover`. `NullServices` — заглушка.

Чистые модули (без Qt, с тестами): `rows` (строки моделей из снимка), `runtime_view`
(свёртка `RuntimeEvent`), `model` (воркер, диффы), `actions` (жест → команда: cue.update,
cue.insert из ассета CUE-12, cue.move, playlist, plugin.set), `fader` (закон фейдера −∞…+12 дБ),
`panic_gesture` (SAFE-02), `keys` (клавиша → действие, CTL-41), `frames` (транспорт кадров),
`i18n`, `theme` (токены UI-01).

## Потоки

```
core thread ──events──► orpheus-ui-model (RuntimeView + rows, ≤ 30 обновл./с)
                              │ CxxQtThread::queue (только изменившиеся JSON)
                              ▼
Qt GUI thread: Backend (singleton) ──► QML (Rows.qml → ListModel, stateJson)
      │ действия                      ▲ таймеры 30 Гц: Backend.meters(), playerStatus() (TelemetryHub)
      ▼
orpheus-ui-commands ──CoreHandle::request──► core  (ошибки → toast «что случилось → что делать»)
orpheus-ui-job / -import / -save / -pages: медленные вызовы UiServices (UI-01: > 5 мс — не в UI)
render threads sd-video ──OutputSink::present──► FrameStore (ArcSwap) ◄── FrameItem (poll seq,
                                                                         updatePaintNode → текстура)
```

## Как кадры попадают в QML

`FrameItem` (C++, `cpp/frameitem.*`, `QML_ELEMENT`) с `source`:
`output:<id>` — кадры выходов, `preview:<screen>` — превью (`VideoOutputs::preview`),
`page:<asset>:<page>:<px>` — страницы документов (рендер `UiServices::page_image` в фоне, кэш
256 шт.). Rust-буфер оборачивается в `QImage` без копии, в GPU — одна загрузка. Измерено:
1080p30 — 30 кадр/с показано при 30 произведённых (release, Apple Silicon). Подробности и
отвергнутые варианты — ADR 0006. `ORPHEUS_FPS_LOG=1` пишет частоты окон выходов в лог.

## Дизайн и переводы

- Токены: `qml/theme/tokens.json` (цвета, отступы, радиусы, шрифты, анимации) → синглтон
  `Theme`; переопределение без пересборки — JSON-файл в `$ORPHEUS_THEME`. Тёмная тема по
  умолчанию. Статусы — цвет **и** символ (▶ ● ○ ⚠ ⏸ ✓ ■). Цели в режиме Show ≥ 44 px (64).
- Шрифт — системный (на macOS — SF с кириллицей); OFL-шрифт в `assets/` пока не добавлен.
- Строки — `qsTr()` (исходные на английском). `i18n/orpheus_ru.ts` — русский (основной
  язык), `orpheus_en.ts` — английский; `build.rs` компилирует их `lrelease` и встраивает.
  Язык: `--lang` > настройки > русский, если он есть в языках ОС > английский. Смена языка
  в настройках применяется после перезапуска. Обновить каталоги:
  `lupdate qml -extensions qml -ts i18n/orpheus_ru.ts i18n/orpheus_en.ts -source-language en -locations none`.

## Сборка

Нужен Qt 6 (Quick, QuickControls2, Qml) того же CPU-типа, что и цель:

```sh
export QMAKE=/opt/homebrew/opt/qt/bin/qmake6     # macOS arm64; xtask/build.sh ставят это сами
cargo build -p sd-app                            # или cargo xtask build
```

`build.rs` проверяет `QMAKE`/версию/архитектуру Qt и печатает понятную подсказку. Версия
`cxx-gen` в `Cargo.lock` должна совпадать с `cxx` (см. ADR 0006).

## Проверки

```sh
cargo test -p sd-ui                 # модели, фейдер, PANIC, клавиши, кадры, токены, языки
crates/sd-ui/scripts/qmllint.sh     # qmllint с типами модуля из последней сборки
orpheus <проект> --screenshot out.png --screenshot-view main|player|screens|inspector|show|presenter|preshow|alerts
```

## Чего здесь быть не должно

- Зависимостей кроме `sd-core`, `sd-model` (+ cxx/cxx-qt, serde, crossbeam, arc-swap,
  tracing) — `cargo xtask check-deps`.
- Бизнес-логики в QML; блокирующих вызовов в UI-потоке; `unsafe` вне `src/bridge/*`.

## Ограничения (честно)

- Не проверено на Windows/Linux и на реальном втором мониторе/проекторе (одно окно-выход
  проверено в режиме `--windowed-outputs`).
- Рендер страниц PDF не проверен (на машине нет PDFium) — Presenter View проверен без
  документа.
- Фейдеры/mute/solo — runtime-команды (`bus.gain` и т. п.), в проект не сохраняются.
- Нет: мастера первого запуска (UI-13), командной палитры (Ctrl+K открывает справку по
  клавишам), сохранения раскладок панелей (UI-10), CPU в строке состояния, режима «Научить»
  для кликера, перетаскивания внутри групп (только перед строкой того же уровня).
- Строки сообщений ядра/движков (ошибки команд, тревоги) — на английском.
