# sd-plugin-host

Хост плагинов (§15): обнаружение и валидация, Luau-песочница для script-плагинов,
JSON-RPC через stdio для process-плагинов с supervisor'ом, проверка разрешений, мост к
ядру и исполнитель cue плагинов для Show Runner.

> Статус: **реализовано (M7)**.

## Ответственность

- **Обнаружение (PLG-10):** пользовательские каталоги (`HostConfig::user_dirs`) и
  `<проект>/plugins/`; папка с `plugin.toml` или архив `.sdplugin` (ZIP, распаковывается в
  `HostConfig::cache_dir` с защитой от zip-slip, symlink'ов и zip-бомб). Локальный плагин
  проекта приоритетнее; среди кандидатов выбирается первый, удовлетворяющий
  `PluginRef.version_req`.
- **Жизненный цикл (§15.5):** `Disabled`, `Loading`, `Active`, `Failed(причина)`,
  `Incompatible(причина)`, `Missing`, а также `NeedsApproval(список)` — PLG-01: плагин
  активируется, только если **все** запрошенные разрешения есть в `PluginRef.granted`.
- **Безопасный режим (PLG-12):** `HostConfig::safe_mode` → все плагины `Disabled`.
- **Script-плагины (PLG-02):** Luau через `mlua` (vendored). Загружены только `coroutine`,
  `table`, `string`, `utf8`, `bit32`, `math`, `buffer`; удалены `os`, `io`, `debug`,
  `require`, `loadstring`, `load`, `getfenv`/`setfenv`, `collectgarbage`; `print` → лог;
  `Lua::sandbox(true)` (глобалы и библиотеки только для чтения); только текстовые чанки
  (байткод отвергается); бюджет времени на каждый вход в Lua через interrupt-callback;
  лимит памяти `set_memory_limit`. Превышение → плагин `Failed`, вклады удалены, Alert
  (§8.7). Каждый скрипт — в своём потоке (никогда не RT), связь с хостом через каналы.
- **API `sd.*`:** `register_cue_kind{id, title, schema, start, stop, pause, resume, arm}`,
  `on(topic, fn)`, `log.debug/info/warn/error`, `command(payload)` → `true | false, msg`,
  `query(what, args)` → `value | nil, msg` (нужен `project.read`), `timer.after(ms, fn)` /
  `timer.cancel(id)` (нужен `timer`), `settings.get(key)` / `settings.set(key, value)`,
  `cue.finished(id)` / `cue.failed(id, reason)` / `cue.progress(id, p, msg)`. `start`
  возвращает `"finished"`/`nil` (сразу завершён), `"running"` (завершится позже) или
  `"failed"`.
- **Process-плагины (PLG-11, PLG-21):** запуск `entry` текущей платформы со stdio,
  JSON-RPC + `Content-Length`, рукопожатие `initialize` (granted + настройки), heartbeat
  `$/ping`; падение/зависание/злоупотребление протоколом → kill, перезапуск с
  экспоненциальной задержкой (макс. 3), затем `Failed`. Каждое входящее сообщение проходит
  лимит размера, проверку схемы и token-bucket по частоте.
- **Мост к ядру:** команды плагинов → `Command { source: Plugin(id) }` после `authorize`
  (Edit/Meta → `project.write`, Runtime → `runtime.control`; `plugin.*` и `app.mode` из
  плагинов запрещены всегда, в т.ч. внутри `edit.batch`). Вклады регистрируются в
  `sd_core::registry::Registries` с `Origin::Plugin(id)` и удаляются (`remove_origin`) при
  выгрузке/сбое. События шины пересылаются по подпискам. Настройки — в проекте
  (`plugin.settings`, PLG-15).

## Публичный API

```rust
let registries = Arc::new(Registries::with_builtins());          // общие с приложением
let mut cfg = HostConfig::new(cache_dir);                         // + user_dirs, safe_mode
let host = PluginHost::new(cfg, Arc::new(core_handle.clone()), registries.clone())?;
let rows: Vec<PluginStatus> = host.load_project(&doc, Some(project_dir)); // PLG-10/01/12/13
// Пользователь подтвердил разрешения → приложение шлёт `plugin.set` и затем:
host.apply_plugin_ref(&plugin_ref, &doc);
// Show Runner (через trait из sd-plugin-api):
let exec: Arc<dyn PluginCueExecutor> = Arc::new(host);           // handles/arm/start/stop/…
exec.start(&CueRequest { cue_id, kind: "demo.say".into(), params, at_us: None })?;
for n in exec.drain_notifications() { /* Running / Finished / Failed / Progress */ }
```

Также: `statuses`, `state`, `wait_for`, `logs` (журнал для окна «Плагины», PLG-30),
`panel` / `send_ui_event` (PLG-22), `settings_changed`, `arm_trigger` / `disarm_trigger`,
`unload`, `unload_all`, `rescan`, `discovery_errors`, `shutdown`. Мост — trait
`CoreBridge` (реализован для `sd_core::CoreHandle`). Лимиты — `ScriptLimits`,
`SupervisorConfig`, `RateLimits`.

## Модель безопасности

- Script-плагины изолированы песочницей Luau внутри процесса; доступ к миру — только `sd.*`
  с проверкой разрешений. Сетевых/файловых API для скриптов в v1 нет.
- Process-плагины **не изолированы средствами ОС** и работают с правами пользователя —
  разрешения ограничивают только то, что они делают *через хост*. UI обязан показывать
  `PROCESS_PLUGIN_WARNING` (PLG-03); статус process-плагина содержит его в `warnings`.
- Данные плагинов никогда не доверенные (PLG-21): лимиты размеров (фрейм 4 МиБ, схемы и
  настройки 256 КиБ, строки лога 4 КиБ), частоты (token bucket), числа подписок/таймеров;
  `cue.finished` принимается только для cue, реально запущенных этим плагином.
- Плагин не может расширить свои права: команды `plugin.*` из плагинов отвергаются.

## Чего здесь быть не должно

- Определений контракта (они в `sd-plugin-api`).
- Зависимостей от `sd-audio`, `sd-video`, `sd-docs`, `sd-io-control`, `sd-engine`.
- Загрузки нативных библиотек плагинов (v1 не поддерживает).
- Обещаний изоляции, которой нет.
- Логики Show Runner: хост только исполняет cue по запросу и сообщает о результате.

## Зависимости

Внутренние: только `sd-model`, `sd-core`, `sd-plugin-api` (§8.8, правило 2). Внешние:
`mlua 0.11.6` (`luau`, `serialize`; MIT; Luau vendored, MIT), `zip 7.3.0` (MIT),
`semver 1.0.28`, плюс workspace `serde`, `serde_json`, `thiserror`, `tracing`,
`crossbeam-channel`. `mlua 0.12` требует rustc 1.88 > MSRV 1.85 workspace.

## Тесты

Юнит-тесты (архивы: zip-slip, бомба; обнаружение и приоритет; авторизация; запросы;
таймеры; rate limit) и интеграционные: `tests/script.rs` (побег из песочницы, байткод,
бесконечный цикл — при загрузке и в cue, в т.ч. через `pcall`, бомба памяти, B.3
round-trip, таймеры/stop, отказ в разрешении и успешные команды, PLG-01/12/13/20, события,
настройки, пример `hello-lua`) и `tests/process.rs` (рукопожатие, cue.start → cue.finished,
crash → 3 перезапуска → `Failed`, зависание → kill, мусор в stdout → ошибка без падения,
отказ `command.send` без разрешения, `.sdplugin`, пример `hello-python` при наличии
`python3`). Тестовый process-плагин — бинарник `orpheus-echo-plugin`
(`tests/bin/echo_plugin.rs`).

```sh
cargo test -p sd-plugin-host
```
