# Разработка плагинов

> **Статус:** заготовка. API плагинов фиксируется на этапе M7 (черновик схем — M1); всё
> ниже может измениться. Справочник API будет генерироваться из JSON-схем (ARC-16, DOCS-04).

## Когда писать плагин

Правило §15.1: если без функции **не работают сценарии S1–S6** — это ядро. Интеграции с
внешним миром, специфичные форматы, экзотические эффекты и «хотелось бы» — плагины
(DMX, Stream Deck, NDI, управление OBS, титры, темы и т. п.). Встроенные функции используют
**те же реестры**, что и плагины.

## Типы плагинов (§15.2)

| Тип | Как работает | Для чего |
|---|---|---|
| `script` | Luau в песочнице внутри приложения, отдельный поток, лимиты | Автоматизация, свои виды cue и триггеры, простые панели |
| `process` | Внешняя программа на любом языке, JSON-RPC через stdio | Интеграции, тяжёлые задачи; сбой не роняет приложение |
| `data` | Только данные: тема, перевод, пресеты, шаблоны cue | Кастомизация без кода (P1) |
| `native` | **Не поддерживается в v1** | — |

## Пакет и манифест

```text
my-plugin/
├── plugin.toml          # манифест (обязателен)
├── main.luau            # для kind = "script"
├── bin/<платформа>/…    # для kind = "process"
├── schemas/*.json       # схемы параметров cue и настроек
├── ui/*.json            # декларативные панели
├── locales/*.json       # переводы
└── README.md  LICENSE
```

Пример `plugin.toml` для process-плагина:

```toml
[plugin]
id          = "org.example.obs-control"   # обратный DNS
name        = "OBS Control"
version     = "0.3.1"                     # SemVer
api_version = "1.0"
kind        = "process"                   # script | process | data
license     = "MIT"

[plugin.entry]
windows-x86_64 = "bin/windows-x86_64/obs-control.exe"
macos-aarch64  = "bin/macos-aarch64/obs-control"
linux-x86_64   = "bin/linux-x86_64/obs-control"

[capabilities]
"net.tcp"         = ["127.0.0.1:4455"]
"runtime.control" = true

[contributes]
cue_kinds = [{ id = "obs.scene", title = "OBS: сменить сцену", schema = "schemas/obs-scene.json" }]
```

Обязательные поля: `id`, `name`, `version`, `api_version`, `kind`, `entry`, `license`,
`capabilities`. Поставка — папка или ZIP-архив `*.sdplugin`.

## Протокол process-плагинов (JSON-RPC 2.0 через stdio)

Каждое сообщение предваряется заголовком `Content-Length: <байты>\r\n\r\n` (как в LSP).
Время — в микросекундах.

```jsonc
// ядро → плагин
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"api_version":"1.0","granted":["net.tcp"],"settings":{}}}
// плагин → ядро
{"jsonrpc":"2.0","id":1,"result":{"plugin_version":"0.3.1","registered":["obs.scene"]}}
// ядро → плагин: запуск cue
{"jsonrpc":"2.0","id":2,"method":"cue.start","params":{"cue_id":"…","kind":"obs.scene","params":{"scene":"Main"},"at_us":1234567890}}
// плагин → ядро: уведомление о завершении
{"jsonrpc":"2.0","method":"cue.finished","params":{"cue_id":"…"}}
```

- **Плагин → ядро:** `register`, `command.send`, `query`, `subscribe`, `log`,
  `settings.get/set`, `timer`, `ui.update`.
- **Ядро → плагин:** `initialize`, `shutdown`, `cue.start/stop/pause/resume/arm`,
  `trigger.arm/disarm`, `event`, `ui.event`, `settings.changed`.

## Разрешения (§15.4)

Принцип «запрещено всё, что не разрешено явно». Пользователь подтверждает список при первом
включении; решение хранится в проекте.

| Разрешение | Смысл |
|---|---|
| `net.udp`, `net.tcp`, `net.http` | Сеть — только к перечисленным хостам/портам |
| `fs.read`, `fs.write` | Перечисленные каталоги (по умолчанию — своя папка данных) |
| `process.spawn` | Запуск перечисленных программ |
| `midi` | MIDI-порты |
| `project.read` / `project.write` | Чтение проекта / Edit-команды |
| `runtime.control` | Runtime-команды (GO, Stop, Next slide…) |
| `audio.tap` | Уровни и спектр |
| `ui.panel` | Панели в интерфейсе |
| `timer` | Таймеры |

> **Важно (PLG-03):** process-плагины в v1 не изолированы средствами ОС и работают с правами
> пользователя. Устанавливайте только доверенные плагины.

## Надёжность

Зависший или упавший плагин перезапускается (до 3 попыток), затем помечается `Failed`;
шоу продолжается. Запуск с `--safe-mode` отключает все плагины.

## Что будет дальше

SDK для Rust (в репозитории), Python и TypeScript, сгенерированные из схем; примеры
`hello-lua`, `hello-python`, `osc-bridge` в `plugins/examples/`.
