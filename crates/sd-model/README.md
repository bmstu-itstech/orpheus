# sd-model

Чистые данные Orpheus: идентификаторы, типы времени, сущности проекта, словарь команд и
событий шины (ARC-10…ARC-15) и структурная валидация документа. Нет ввода-вывода, нет потоков,
нет логики исполнения.

## Ответственность

- Типы, которые сериализуются в файлы проекта (`serde`, JSON) и описываются схемами
  (`schemars`, ARC-16).
- Сериализуемые команды `Command { id, source, ts, payload }` и их классификация
  Edit / Runtime (ARC-10, ARC-11).
- События ядра (`Event`, `DocChange`, `RuntimeEvent`, `Alert`) и типизированные ошибки
  с подсказкой «что делать» (`CommandError`, ARC-15).
- Время — целые микросекунды `TimeUs(i64)`; явные преобразования в отсчёты (CLK-01).
- Сохранение неизвестных полей (`Extra`) для прямой совместимости (DAT-04).

## Публичный API

| Модуль | Содержимое |
|---|---|
| `ids` | `Id<T>` (UUIDv7, сериализуется строкой; `new`, `from_raw`, `as_str`) и псевдонимы `ProjectId`, `AssetId`, `BusId`, `PlayerId`, `PlaylistId`, `PlaylistItemId`, `OutputId`, `ScreenId`, `LayerId`, `SequenceId`, `CueId`, `MappingId`, `CommandId`, `JobId` |
| `time` | `TimeUs` — `to_samples`, `from_samples`, `saturating_add/sub`, `clamp_non_negative`, `display` |
| `entities` | `Project`, `ProjectSettings`, `RunMode`, `PluginRef`, `Library`, `Asset`, `AssetKind`, `MediaRef` (+ `MEDIA_ROOT_PREFIX`), `Probe`, `Curve`, `Buses`, `Bus`, `LimiterSettings`, `AudioRoute`, `Player`, `PlayerSettings`, `Playlist`, `PlaylistItem`, `PlaylistMode`, `EndAction`, `SwitchMode`, `Marker`, `Outputs`, `Output`, `OutputKind`, `Screen`, `ScreenMapping`, `Rect`, `FitMode`, `Layer`, `Transform`, `BlendMode`, `Mappings`, `Mapping`, `ControlSource`, `MidiMessageKind`, `MappingContext`, `slug()` |
| `cue` | `Cue`, `CueState`, `Timing`, `ContinueMode`, `Trigger`, `GroupMode`, `Sequence`, `SequenceKind`; функции `find_cue_mut`, `remove_cue`, `number_between` (CUE-04) |
| `command` | `Command` (`new`, `ui`), `CommandSource`, `CommandClass`, `CommandPayload` (`class`, `kind`, `allowed_in_show`), `CueRef`, `AppMode`, `TestSignal` |
| `event` | `Event`, `DocChange`, `RuntimeEvent`, `Alert`, `AlertLevel`, `DeviceStatus` |
| `error` | `CommandError`, `ErrorCode` |
| `document` | `Document` — части под `Arc` (дешёвые снимки); `new_default`, `player`, `screen`, `sequence`, `main_cue_list`, `asset` |
| `validate` | `validate(doc, known_cue_kinds) -> Vec<Issue>`, `Issue`, `Severity` |

Корень crate'а реэкспортирует основные типы (`Command`, `Cue`, `Document`, `Event`, `Id`,
`TimeUs`, …), а также `SCHEMA_VERSION` и `Extra`.

## Чего здесь быть не должно

- Зависимостей от других crate'ов Orpheus (§8.8, правило 1).
- Ввода-вывода (файлы, сеть, устройства), потоков, таймеров, логирования.
- Логики применения команд (это `sd-core::apply`) и исполнения cue (`sd-engine`).
- Платформо-зависимого кода и `unsafe`.
- Изменений формата без новой `SCHEMA_VERSION`, миграции в `sd-storage` и «золотых» файлов
  (DAT-03).

## Зависимости

Внутренние: **никаких**. Проверяется `cargo xtask check-deps` (правила в `xtask/src/deps.rs`).
Внешние: `serde`, `serde_json`, `schemars`, `uuid`, `thiserror` (см. ADR 0002).

## Требования и тесты

Покрытые ID (имена тестов начинаются с ID): ARC-10, ARC-11, CUE-04, DAT-04, CLK-01 —
см. `docs/traceability.md`.

```sh
cargo test -p sd-model
```

## Timeline (M6, ADR 0008)

Модуль `timeline`: `Timeline`, `Track`/`TrackKind`, `Clip`, `Keyframe`/`Interp`, `Marker`/
`MarkerAction`, `AutomationTarget`, ID `TimelineId`/`TrackId`/`ClipId`/`MarkerId`, команды
`TimelineEdit` и `TimelineRuntime` (в `CommandPayload` как `TimelineEdit(..)`/`TimelineRuntime(..)`,
JSON-вид `{"kind": "timeline.…"}`), чистые запросы `evaluate` (TL-02) и `Track::range` (TL-07).
`Document::timelines`, `Document::timeline(key)`; `DocChange::Timeline/Timelines`;
`Trigger::TimelineMarker` (TRG-01). Инвариант: клипы дорожки отсортированы и не пересекаются.
