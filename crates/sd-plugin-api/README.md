# sd-plugin-api

Публичный контракт плагинов (§15.6): типы манифеста, сообщения протокола, версии API и
Rust-SDK. Один контракт для script- (Luau) и process-плагинов (JSON-RPC через stdio) —
различается только транспорт.

> Статус: **заглушка**. Черновик схем — M1, реализация — M7. Ниже — **планируется**.

## Ответственность (планируется)

- Модель `plugin.toml` (Приложение B.1): `id`, `name`, `version`, `api_version`, `kind`
  (`script | process | data`), `entry`, `license`, `capabilities`, `contributes`, `settings`.
- Перечень разрешений (§15.4): `net.udp`, `net.tcp`, `net.http`, `fs.read`, `fs.write`,
  `process.spawn`, `midi`, `project.read`, `project.write`, `runtime.control`, `audio.tap`,
  `ui.panel`, `timer`.
- Сообщения JSON-RPC 2.0 (Приложение B.2): `initialize`, `shutdown`, `cue.start/stop/pause/
  resume/arm`, `trigger.arm/disarm`, `event`, `ui.event`, `settings.changed`; от плагина —
  `register`, `command.send`, `query`, `subscribe`, `log`, `settings.get/set`, `timer`,
  `ui.update`, `cue.finished`.
- Фрейминг `Content-Length` (как в LSP); время — микросекунды.
- Версионирование `api_version = major.minor` (PLG-20); схема декларативного UI (PLG-22).
- Генерация JSON-схем (ARC-16) → `sdk/schemas/`, из них — SDK Python/TypeScript (PLG-24).

## Чего здесь быть не должно

- Реализации хоста: загрузки, песочницы, supervisor'а (это `sd-plugin-host`).
- Зависимостей от `sd-core` и движков — контракт должен быть стабильным и лёгким.
- Нестабильных/внутренних типов ядра: только то, что обещано плагинам по SemVer.
- Нативного ABI (dll/so) — не поддерживается в v1.

## Зависимости

Внутренние: только `sd-model`. Проверяется `cargo xtask check-deps`.

## Тесты

Сериализация сообщений («золотые» JSON), совместимость версий, conformance-тесты SDK
(PLG-21, PLG-24).

```sh
cargo test -p sd-plugin-api
```
