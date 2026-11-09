# Трассировка требований: ID → код → тест (QA-03)

Каждое требование P0 должно быть покрыто хотя бы одним тестом. Имена тестов начинаются с ID
требования в нижнем регистре (`ARC-17` → `arc_17_…`), поэтому таблицу можно сверить
командой:

```bash
grep -rnoE 'fn [a-z]{2,6}_[0-9]{2}_[a-z0-9_]*' crates xtask
```

Таблица обновляется при закрытии каждого этапа (вручную; автоматическая генерация — план).
Последнее обновление: **2026-11-10** (M0/M1, `sd-model`, `sd-core`, `xtask`). Тесты
`sd-storage`, `sd-audio`, `sd-docs`, `sd-io-control`, `sd-engine` добавляются по мере
готовности этих crate'ов.

| ID | Требование (кратко) | Crate / модуль | Тест(ы) | Статус |
|---|---|---|---|---|
| ARC-10 | Команда `{id, source, ts, payload}`, serde | `sd-model::command` | `arc_10_command_json_shape` | ✅ покрыто |
| ARC-11 | Edit / Runtime классификация | `sd-model::command` | `arc_11_classification` | ✅ покрыто |
| ARC-15 | Типизированные ошибки, состояние не меняется при ошибке | `sd-core::core` | `arc_15_errors_are_typed_and_state_unchanged` | ✅ покрыто |
| ARC-17 | Undo/Redo, глубина ≥ 200, группировка | `sd-core::core`, `sd-core::undo` | `arc_17_undo_redo_round_trip`, `arc_17_depth_at_least_200_and_grouping` | ✅ покрыто |
| CLK-01 | Время — целые µs / отсчёты, без float-накопления | `sd-model::time` | `clk_01_sample_conversion_is_exact_for_whole_seconds`, `clk_01_samples_round_trip_within_one_sample` (proptest) | ✅ покрыто |
| DAT-04 | Неизвестные поля сохраняются; read-only проект | `sd-model::entities`, `sd-core::core` | `dat_04_unknown_fields_are_preserved`, `dat_04_read_only_blocks_edits` | ✅ покрыто |
| SAFE-01 | Режим Show: Edit запрещены, кроме разрешённого списка; Runtime разрешены | `sd-core::core` | `safe_01_edits_blocked_in_show_runtime_allowed_list_works` | ✅ покрыто |
| CUE-04 | Нумерация cue: вставка номера между соседями | `sd-model::cue` | `cue_04_number_between` | ✅ покрыто |
| CUE-12 | Вид cue по типу ассета (реестр) | `sd-core::registry` | `cue_12_kind_from_asset` | ✅ покрыто |
| AUD-16 | Заблокированный плейлист не редактируется | `sd-core::core` (apply) | `aud_16_locked_playlist_rejects_edits` | ✅ покрыто (часть ядра) |
| NFR-14 | Долгие операции в фоне, прогресс и отмена | `sd-core::jobs` | `nfr_14_job_reports_progress_and_can_be_cancelled` | ✅ покрыто (механизм Jobs) |
| NFR-13 | Модули не нарушают правила зависимостей (§8.8) | `xtask::deps` | `nfr_13_clean_workspace_passes`, `nfr_13_model_must_not_depend_on_internal_crates`, `nfr_13_backends_must_not_depend_on_each_other`, `nfr_13_engine_and_ui_and_storage_are_restricted`, `nfr_13_composition_roots_may_depend_on_everything`, `nfr_13_external_deps_are_ignored_and_unknown_crates_flagged`, `nfr_13_duplicate_kinds_reported_once`; CI: `cargo xtask check-deps` | ✅ покрыто |
| ARC-12 | Единственный писатель, Runtime ≤ 1 мс | `sd-core::core`, `sd-core::handle` | — (архитектурно; тест времени Runtime-команды — план) | ⏳ нет теста |
| ARC-13 | Чтение снимков `Arc<Snapshot>` без блокировок | `sd-core::core` (`ArcSwap`) | — (план: тест конкурентного чтения) | ⏳ нет теста |
| ARC-14 | События + отдельный канал телеметрии | `sd-core::events`, `sd-core::telemetry` | — (план) | ⏳ нет теста |
| CLK-02 | `TimeSource`: аудио-часы или монотонные | `sd-core::clock` | — (план) | ⏳ нет теста |

## Не покрыто (P0, вне M0/M1)

Все остальные P0-требования (AUD, VID, DOC, CUE, RUN, CTL, PLG, NFR-01…NFR-07 и др.)
закрываются на этапах M2–M7. Требования к процессу (BLD-01…04, BLD-10/11, QA-01, SEC-04,
DOCS-01/02) проверяются наличием артефактов и CI, а не модульными тестами:

| ID | Чем подтверждается |
|---|---|
| BLD-01/02 | `cargo xtask bootstrap|build|run|test|check|package` (`xtask/`) |
| BLD-03 | `scripts/build.sh`, `scripts/build.ps1` |
| BLD-04 | Таблица предварительных требований в `README.md` |
| BLD-10/11, QA-01 | `.github/workflows/ci.yml`, `.github/workflows/release.yml` |
| SEC-04 | `SECURITY.md` |
| DOCS-01/02 | `README.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, шаблоны `.github/`, `docs/adr/0000-template.md` |
| REP-02 | `crates/*/README.md` |
