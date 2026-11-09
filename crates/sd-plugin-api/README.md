# sd-plugin-api

Публичный контракт плагинов (§15.6): типы манифеста, разрешения, сообщения протокола,
декларативный UI, версия API и trait исполнителя cue плагинов. Один контракт для script-
(Luau) и process-плагинов (JSON-RPC через stdio) — различается только транспорт.
Doc-комментарии в коде — это и есть справочник API.

> Статус: **реализовано (M7)**. Версия API: `API_VERSION = "1.0"`.

## Ответственность

| Модуль | Содержимое | Требования |
|---|---|---|
| `manifest` | `Manifest::parse(&str)` — разбор и валидация `plugin.toml` (§15.3, Прил. B.1): обязательные `id` (обратный DNS), `name`, `version` (SemVer), `api_version` (`major.minor`), `kind` (`script \| process \| data`), `entry` (строка для script, таблица по платформам для process; значение — путь или `[программа, аргументы…]`, ключ `any` — запасной), `license`, `capabilities`; необязательные `authors`, `description`, `homepage`, `platforms`, `contributes {cue_kinds, panels, triggers, actions, importers}`, `settings.schema`, `dependencies`. `api_compat()` / `Manifest::compatibility()` → `Compatible \| Deprecated \| Incompatible` | PLG-20 |
| `capability` | `Capability` (13 разрешений §15.4), `Scope` (`true` или белый список `host:port` / каталогов / программ), `CapabilitySet::allows / allows_target / restrict_to_granted` — запрещено всё, что не разрешено явно | PLG-01 |
| `rpc` | `Message` (Request / Notification / Response) с проверкой входа (`MessageLimits`: глубина, длина строк и метода), `RpcError` + коды (`codes::*`), каталог методов `methods::*`, типизированные параметры (`InitializeParams`, `CueStartParams`, `RegisterParams`, `UiUpdateParams`, …), темы событий `event_topics(&Event)` | PLG-21, PLG-23 |
| `framing` | `FrameReader` / `write_frame` — фрейминг `Content-Length` поверх `Read`/`Write` с лимитом размера; восстанавливается после мусора, гигантские фреймы — фатальная ошибка | PLG-21 |
| `ui` | `UiPanel`, `UiNode` (button, toggle, slider, text_input, list, table, dropdown, color, group, label), `validate(&UiLimits)` — глубина, число узлов, размеры текста, уникальность id | PLG-22 |
| `executor` | trait `PluginCueExecutor`, `CueRequest`, `CueNotification`, `CueExecError` — интерфейс для Show Runner | PLG-23 |
| crate root | `API_VERSION*`, `PROCESS_PLUGIN_WARNING(_RU)` — честное предупреждение для UI | PLG-03 |

Все публичные типы протокола имеют `schemars::JsonSchema`, чтобы позже генерировать
`docs/api/*.schema.json` и SDK (ARC-16, PLG-24).

### Методы (Прил. B.2)

- Ядро → плагин (запросы): `initialize`, `shutdown`, `cue.start/stop/pause/resume/arm`,
  `trigger.arm/disarm`, `$/ping` (heartbeat). Уведомления: `event`, `ui.event`,
  `settings.changed`, `timer.fired`.
- Плагин → ядро (запросы): `register`, `command.send`, `query`, `subscribe`, `log`,
  `settings.get/set`, `timer`, `ui.update`. Уведомления: `cue.finished`, `cue.failed`,
  `cue.progress` (и `log`).

`command.send` принимает `CommandPayload` в JSON-форме (`{"kind":"transport.go"}`).
Темы `cue.*` доступны без разрешений, остальные (`document.changed`, `runtime.*`, `alert`,
`job.progress`) требуют `project.read`.

## Модель безопасности (контракт)

- Разрешения: манифест *запрашивает*, проект хранит *выданные* имена (`PluginRef.granted`);
  эффективный набор = запрошенное ∩ выданное, причём выдача имени даёт ровно область из
  манифеста, не больше.
- Данные плагина никогда не доверенные: все сообщения проходят `Message::from_slice` с
  лимитами, фреймы ограничены по размеру, UI-разметка — `validate`.
- Process-плагины в v1 **не изолированы ОС** — строка `PROCESS_PLUGIN_WARNING` обязательна
  в UI (PLG-03).

## Чего здесь быть не должно

- Реализации хоста: загрузки, песочницы, supervisor'а, потоков, процессов (это
  `sd-plugin-host`).
- Зависимостей от `sd-core` и движков — контракт должен быть стабильным и лёгким.
- Нестабильных/внутренних типов ядра: только то, что обещано плагинам по SemVer.
- Нативного ABI (dll/so) — не поддерживается в v1.

## Зависимости

Внутренние: только `sd-model`. Внешние: `serde`, `serde_json`, `schemars`, `thiserror`
(workspace), `toml 1.2.1` (MIT OR Apache-2.0), `semver 1.0.28` (MIT OR Apache-2.0).

## Тесты

Пример Прил. B.1 и сообщения Прил. B.2 разбираются; отказ на некорректных полях; PLG-20;
сопоставление областей разрешений и запрет `..`; property-тесты фрейминга (случайный вход
не вызывает паники; round-trip); лимиты UI.

```sh
cargo test -p sd-plugin-api
```
