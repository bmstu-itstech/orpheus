# sd-core

Сердце Orpheus (§8.3): однописательное хранилище документа, обработка команд, Undo/Redo,
публикация событий и неизменяемых снимков, реестры расширений, фоновые задачи и
**интерфейсы движков**, через которые `sd-engine` управляет звуком, видео и документами.

## Ответственность

- Единственный поток, изменяющий документ (ARC-12); команды обрабатываются по порядку.
- Запросы читают снимки `Snapshot = Arc<Document>` без блокировок (ARC-13).
- События на шине (ARC-14); телеметрия — отдельный канал «последнее значение побеждает».
- Undo/Redo на уровне команд: глубина 200, группировка (ARC-17).
- Правила режима Show: Edit-команды запрещены, кроме списка разрешённых (SAFE-01);
  режим только для чтения (DAT-04); блокировка плейлистов (AUD-16).
- Traits движков (`AudioEngine`, `VideoEngine`, `DocumentEngine`) — §8.8, правило 3.

## Публичный API

| Модуль | Содержимое |
|---|---|
| `core` | `Core` — `new`, `execute`, `tick`, `document`, `snapshot_cell`, `bus`, `undo_stack`, `begin_undo_group`/`end_undo_group`, `replace_document`, `set_runtime`, `set_observer`, `set_read_only`, `allow_in_show`, `app_mode`, `is_dirty`, `mark_saved`; traits `RuntimeHandler` (реализует `sd-engine`) и `EditObserver` (журнал команд, DAT-07) |
| `handle` | `CoreHandle` — ядро в собственном потоке: `spawn`, `send`, `request`, `with_core`, `snapshot`, `subscribe`, `bus`, `shutdown` |
| `apply` | `apply_edit(doc, cmd)` — применение Edit-команды к документу |
| `undo` | `UndoStack`, `UndoRecord` (снимки до/после + `DocChange`), `DEFAULT_DEPTH = 200` |
| `events` | `EventBus` (`subscribe`, `publish`, `publish_all`), `EventReceiver` |
| `telemetry` | `TelemetryHub`, `Slot<T>`, `MeterReading` |
| `jobs` | `JobManager` (`spawn`, `cancel`, `running`, `shutdown`), `JobContext` (`progress`, `is_cancelled`), `JobError` (NFR-14) |
| `registry` | `Registry<T>`, `Registries::with_builtins`, `Origin`, `RegistryError`, `CueKindInfo`, `TriggerKindInfo`, `ActionInfo`, `ImporterInfo`, `PanelInfo`, `InspectorInfo`, `ControlSurfaceInfo`, `ExporterInfo`, `ThemeInfo` (§8.6) |
| `clock` | trait `TimeSource`, `MonotonicClock`, `ManualClock` (виртуальное время для тестов, CLK-02) |
| `engines` | traits `AudioEngine`, `VideoEngine`, `DocumentEngine`; типы `EngineError`, `Ramp`, `LoopMode`, `VoiceId`, `VoiceSpec`, `AudioEvent`, `LayerSlot`, `LayerContent`, `LayerProps`, `Transition`, `OnEnd`, `RgbaImage`, `VideoEvent`, `DocInfo`, `DocEvent` |

Реэкспорт: `Core`, `RuntimeHandler`, `CoreHandle`, `EventBus`, `EventReceiver`, `Snapshot` и
основные типы `sd-model`.

## Чего здесь быть не должно

- Реальных бэкендов (cpal, libmpv, PDFium, сеть) — только интерфейсы.
- Ввода-вывода файлов проекта (это `sd-storage`), Qt/UI-кода (`sd-ui`).
- Логики исполнения cue и планировщика (`sd-engine`).
- Долгих операций в потоке ядра: Runtime-команда ≤ 1 мс, всё тяжёлое — в `jobs`.

## Зависимости

Внутренние: только `sd-model`. Проверяется `cargo xtask check-deps`.
Внешние: `serde`, `serde_json`, `thiserror`, `tracing`, `arc-swap`, `crossbeam-channel`;
dev: `proptest` (ADR 0002). Архитектура Undo — ADR 0003, traits движков — ADR 0004.

## Требования и тесты

Покрытые ID: ARC-15, ARC-17, AUD-16, DAT-04, SAFE-01, NFR-14, CUE-12 — см.
`docs/traceability.md`.

```sh
cargo test -p sd-core
```

## Timeline (M6)

`timeline_edit` — чистые алгоритмы правки таймлайна (вставка без перекрытий, перенос
нескольких клипов, trim с in-point, split с непрерывной огибающей, ripple delete/insert,
`snap_points`/`snap`/`snap_span`) и `apply` для `timeline.*`, вызываемый из `apply_edit`.
Реестр: встроенный вид cue `timeline` и вид триггера `timeline_marker`.
