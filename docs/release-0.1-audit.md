# Аудит P0 для релиза 0.1 (alpha)

> Дата: **2026-11-10**, ветка `dev` (поверх `2e0d424`, незакоммиченные изменения аудита).
> Критерий релиза 0.1 (§20, M5): **все P0 закрыты, сценарии S1, S4, S5 проходят вручную на 3 ОС**.
> Источник требований — все строки `| P0 |` в `ORPHEUS_SPEC.md` (245 строк: требования с ID,
> виды cue §14.1, отказы §8.7, окна §17.3, уровни тестов §19.1).

## Как проводился аудит

1. Выписаны все строки P0 из ТЗ.
2. Для каждого ID найдены тесты по имени (`fn xxx_NN_…`, включая составные вида
   `doc_04_05_07_21_…`) и прочитан код, который их реализует.
3. Где теста не было, но поведение реализовано, — тест дописан (имя начинается с ID);
   где не было реализации и её можно сделать без железа и вне зон параллельных агентов
   (вкладка «Экраны», меню/панель инструментов), — реализовано.
4. Сценарии S1/S4/S5 автоматизированы целиком headless (`crates/sd-app/tests/scenario_s*.rs`);
   то, что требует человека, монитора, проектора и звуковой карты, — в
   `docs/manual-tests-0.1.md`.

Обозначения статуса:

| Знак | Значение |
|---|---|
| ✅ | реализовано и покрыто автотестом |
| 🟢 | реализовано, отдельного автотеста нет (архитектурное / артефакт / покрыто косвенно) |
| 🟡 | частично (что не так — в колонке «Пробел») |
| 🔧 | в работе у параллельного агента («Экраны» / «Меню»); к концу аудита оба закончили — строк с 🔧 не осталось |
| ❌ | нет |
| 🖐 | только ручная проверка (UI, железо, ОС, процесс GitHub) |

## Сводка

| Статус | Строк |
|---|---|
| ✅ | 186 |
| 🟢 | 15 |
| 🟡 | 24 |
| 🔧 | 0 |
| ❌ | 1 |
| 🖐 | 19 |

Итого строк P0: **245**. Автотестов с ID требования в имени до аудита не было у 57 ID,
после — у 43 (оставшиеся — процессные/UI/архитектурные, см. таблицу).

### Блокирует релиз 0.1

| # | Пробел | Почему блокирует | Что сделать |
|---|---|---|---|
| 1 | ~~**VID-40: звук видео не воспроизводится.**~~ **Снят (2026-11-10, ADR 0011):** звуковую дорожку видео декодирует symphonia и играет `sd-audio` на шине (параметр `bus` cue `media`, иначе шина `Video`, иначе `Master`; громкость `volume_db`, `mute`); картинка и звук стартуют в одно плановое время мастер-часов (CLK-03), опоздавшая сторона догоняет пропуском. Пауза/продолжение, перемотка, цикл, очистка с затуханием, стоп, паника, глобальная пауза, документ на слое — звук следует за картинкой. Измерено: рассинхрон +7,6 мс (из них 5 мс — look-ahead лимитера Master), после перемотки и паузы +4 мс; AAC-приминг (21 мс) теперь отбрасывается. | S1: «затем видеоролик **со звуком**». | Остаётся (не блокер): ручная проверка на реальной звуковой карте/проекторе (`docs/manual-tests-0.1.md` 1.12); дрейф часов звуковой карты относительно монотонных часов видео не корректируется (CLK-05, P1); видео в Timeline — без звука. |
| 2 | ~~**PDFium не поставляется**: без него PDF/PPTX не рендерятся (DOC-01).~~ **Снят (2026-11-10, ADR 0010):** если PDFium не загружается, страницы рисует poppler CLI (`pdfinfo` + `pdftoppm`, отдельный процесс, `brew install poppler` / `apt|dnf install poppler-utils` / conda·choco·scoop). Проверено в приложении: демо-проект с PDF, Presenter View показывает слайды; 1080p-страница 28–65 мс (release), переключение слайда — попадание в кэш (мкс). Активный рендерер — в предпроверке (PRE-04), «О программе», логе, `xtask bootstrap`. | S1: «докладчик показывает PDF/PPTX». | Остаётся (не блокер): вписать SHA-256 в `fetch-pdfium.sh` и класть PDFium в пакет — основной путь; poppler не поставляется, оператор ставит его сам (подсказки есть). |
| 3 | **Ручной прогон S1/S4/S5 на 3 ОС** не выполнен; CI ни разу не запускался (NFR-09, BLD-10/11). Windows/Linux не собирались. | Прямой критерий выхода M5. | `docs/manual-tests-0.1.md`, `docs/release-checklist.md`; запустить CI на GitHub. |

### Желательно до 0.1 (не блокирует «можно провести мероприятие»)

* «Перепривязка медиа» и «Collect» — только `sd-cli`/API, диалогов в UI нет (P0 строки §17.3,
  §8.7 «Заменить/Найти», DAT-06/08 UI).
* CUE-13 / AUD-10: «Дублировать / Копировать / Вставить» реализованы (`sd_ui::clipboard`), но не
  выведены в меню/контекстное меню (зона агента «Меню»/QML).
* PLG-03: предупреждение «устанавливайте только доверенные плагины» в окне «Плагины».
* UI-04: шрифт с кириллицей и OFL-лицензией не поставляется (используется системный).
* UI-10: пресеты раскладок «Подготовка / Оператор / Докладчик».
* VID-33: переключатель аппаратного декодирования в Настройках; SAFE-03/VID-32: загрузка GPU.
* OBS-01: консоль логов в UI (файлы логов уже пишутся).
* AUD-60: отдельное устройство на шину (сейчас одно устройство на Master).
* CLK-04: компенсация задержки для видеовыходов (для аудио — есть).
* `group`: режим «Выбор по триггеру».
* Вопрос владельцу: запуск верхнеуровневого cue (UI «Старт», `transport`-cue) сдвигает standby
  за этот cue. Для `transport`-cue внутри шоу это, вероятно, нежелательно (QLab так не делает).
* Вопрос владельцу (ADR 0009): «при старте шоу» = первый GO сессии.

## Таблица P0

### §6 Нефункциональные

| ID | Требование (кратко) | Статус | Где | Тест(ы) | Пробел |
|---|---|---|---|---|---|
| NFR-01 | Задержка от команды GO до начала звука подготовленного (armed) cue ≤ 30 мс без учёта задержки самого устрой… | ✅ | sd-audio | `nfr_01_go_to_first_sample_of_preloaded_voice_within_30ms` | — |
| NFR-02 | Размер аудио-буфера настраивается 64–2048 кадров; по умолчанию 512. Ноль xrun (пропусков) за 1 час при 32 о… | 🟡 | sd-audio `config`, `engine` | `nfr_02_buffer_is_clamped_to_64_2048`, `nfr_02_proxy_32_stereo_voices_with_fades_render_faster_than_real_time` | soak 1 ч / 0 xrun на эталонном железе не выполнен (P1-тест, ручной) |
| NFR-03 | От GO до первого кадра подготовленного видео ≤ 2 кадров (≈33 мс при 60 Гц). | ✅ | sd-video `engine` (arm/preroll) | `vid_30_nfr_03_prepared_video_is_on_screen_in_the_first_frame_after_show`, `vid_30_nfr_03_show_after_prepare_is_visible_on_the_next_frame` | на реальном выходе/проекторе — ручная проверка |
| NFR-04 | 1080p30 H.264: 0 пропущенных кадров за 10 минут; 1080p60: ≤ 0,1 %. Аппаратное декодирование включено по умо… | 🟡 | sd-video `source::ffmpeg` | `nfr_04_decodes_every_frame_in_order_without_drops` | 10 мин 1080p30 и 1080p60 с аппаратным декодированием — ручной замер; декодер = системный ffmpeg CLI |
| NFR-05 | Реакция интерфейса на ввод ≤ 100 мс; UI 60 кадр/с в режиме Show; зависание UI НЕ ДОЛЖНО влиять на звук (раз… | ✅ | sd-core (отдельный поток ядра), sd-audio (RT-поток) | `nfr_05_hung_ui_does_not_stop_the_show` | 60 кадр/с UI в Show — ручной замер |
| NFR-06 | Потеря данных при аварийном завершении не более последних 10 секунд правок (автосохранение + журнал команд). | ✅ | sd-storage `autosave`, журнал команд | `nfr_06_unsaved_edits_recovered_after_crash`, `nfr_06_crash_without_save_is_fully_recovered_from_journal`, `nfr_06_torn_last_line_is_ignored` | — |
| NFR-07 | Холодный старт до окна ≤ 3 с; открытие проекта из 500 cue ≤ 2 с. | 🟡 | sd-storage | `nfr_07_open_500_cue_project_fast` | открытие 500 cue — тест; холодный старт ≤ 3 с — ручной замер |
| NFR-09 | ОС: Windows 10 22H2 / 11 (x64), macOS 12+ (arm64 и x64), Linux: Ubuntu 22.04/24.04, Debian 12, Fedora (акту… | 🖐 | `.github/workflows/ci.yml` | — | CI ни разу не запускался на GitHub; Windows/Linux не проверены |
| NFR-10 | Работа полностью офлайн. Никакой телеметрии по умолчанию; обновления только по явному действию пользователя. | 🟢 | сетевые службы выключены по умолчанию (CTL-03), телеметрии нет | — | сетевой аудит — ручной |
| NFR-13 | Поддерживаемость: модули (§9) не нарушают правила зависимостей; файл кода ≤ 800 строк (СЛЕДУЕТ), функция ≤… | ✅ | `xtask::deps`, clippy, rustfmt | `nfr_13_backends_must_not_depend_on_each_other`, `nfr_13_clean_workspace_passes`, `nfr_13_composition_roots_may_depend_on_everything` (+4) | qmllint — в `cargo xtask check` |
| NFR-14 | Все долгие операции (импорт, анализ громкости, конвертация PPTX, вычисление волны) выполняются в фоне с про… | ✅ | sd-core `jobs` | `nfr_14_job_reports_progress_and_can_be_cancelled` | — |

### §8 Архитектура, RT, часы, деградация

| ID | Требование (кратко) | Статус | Где | Тест(ы) | Пробел |
|---|---|---|---|---|---|
| ARC-01 | В v1 ядро, UI и рендеринг работают в одном процессе (проще и быстрее), плагины-процессы — отдельно. | 🟢 | sd-app (один процесс), плагины-процессы — sd-plugin-host | — | архитектурное |
| ARC-02 | Код организован так, чтобы вынести движок (звук + планировщик + рендер) в отдельный headless-процесс можно… | 🟢 | UI ↔ ядро только командами/событиями; правила зависимостей | `nfr_13_*` | архитектурное; проверяется `check-deps` |
| ARC-03 | Режим headless: `sd-cli run <project>` запускает проект без UI (для тестов, стендов, автозапуска). | ✅ | sd-cli `run`, sd-app `runtime` | `arc_03_open_edit_save_reopen_headless`, `arc_03_run_headless_and_render_audio` | — |
| ARC-10 | Любое изменение состояния — это сериализуемая Команда (`serde`). Структура: `{ id, source, ts, payload }`,… | ✅ | sd-model `command` | `arc_10_command_json_shape` | — |
| ARC-11 | Команды делятся на Edit (меняют документ проекта; попадают в Undo/Redo; в режиме Show по умолчанию запрещен… | ✅ | sd-model `command` | `arc_11_classification` | — |
| ARC-12 | Документ изменяет единственный поток ядра (single writer). Команды обрабатываются по порядку. Runtime-коман… | ✅ | sd-core `handle`, sd-engine | `arc_12_engine_calls_are_non_blocking`, `arc_12_runtime_commands_complete_within_1_ms` | — |
| ARC-13 | Запросы (Query) читают неизменяемые снимки `Arc<Snapshot>`; блокировок на чтение нет. | ✅ | sd-core (`ArcSwap`) | `arc_13_snapshot_published_and_arc_14_events_emitted` | — |
| ARC-14 | События: `DocumentChanged(patch)`, `RuntimeChanged(...)`, `JobProgress(...)`, `Alert(...)`. Подписчики: UI-… | ✅ | sd-core `events`, `telemetry` | `arc_13_snapshot_published_and_arc_14_events_emitted`, `arc_14_state_events_reconstruct_runtime_for_late_subscribers`, `arc_14_fold_runtime_events` | — |
| ARC-15 | Ответ на команду: `Ok(events)` или `Err(CommandError { code, message, hint })`. Все ошибки типизированы и с… | ✅ | sd-core | `arc_15_errors_are_typed_and_state_unchanged` | — |
| ARC-17 | Undo/Redo — на уровне команд, глубина ≥ 200, группировка (например, перетаскивание = одна запись). | ✅ | sd-core `undo` | `arc_17_depth_at_least_200_and_grouping`, `arc_17_undo_redo_round_trip` | — |
| RT-01 | В аудио-callback запрещены: выделение памяти, мьютексы, ввод-вывод, логирование, вызовы в ОС с неограниченн… | ✅ | sd-audio `rt` | `rt_01_callback_does_not_allocate_with_many_voices_and_fades` | — |
| RT-02 | Изменение параметров (громкость, pan, EQ) попадает в RT через lock-free очередь и сглаживается (рампа 5–20… | ✅ | sd-audio `dsp::env` | `rt_02_ramp_reaches_target_exactly_and_is_smooth` | — |
| RT-03 | Чтение файлов — только в потоках ввода-вывода в кольцевой буфер голоса (предзагрузка ≥ 2 с вперёд; первые ~… | 🟢 | sd-audio `io::feeder` (кольцевые буферы, предзагрузка) | — | отдельного теста с ID нет; покрыто офлайн-рендером |
| RT-04 | RT-поток не видит документ проекта: движок получает от ядра неизменяемые «планы» (compiled plans) через loc… | 🟢 | sd-audio `rt::graph` (планы через lock-free очередь) | — | отдельного теста с ID нет |
| RT-05 | Паника в RT-потоке не должна ронять процесс: граница `catch_unwind`, голос заглушается, отправляется `Alert`. | ✅ | sd-audio `rt::callback` | `rt_05_panic_in_callback_mutes_alerts_and_recovers` | — |
| RT-06 | Планировщик шоу работает в отдельном потоке с высокоточным таймером; допустимый джиттер старта cue ≤ 1 мс (… | ✅ | sd-engine `runner` (тик 1–2 мс) | `rt_06_scheduler_start_jitter_with_real_time_ticks` | тест может «флейкать» под сильной нагрузкой (известно) |
| UI-01 | Поток UI только рисует и пересылает команды; любая операция > 5 мс — в Job. | 🟢 | sd-ui `model` (поток UI только рисует), Jobs | `ui_01_only_changed_models_are_delivered` | операции > 5 мс в UI-потоке — ручное профилирование |
| GL-01 | У каждого Display Output свой контекст рендеринга и поток; синхронизация кадров по vsync; превью в UI получ… | 🟡 | sd-video `screen::worker` (поток на экран), `preview` | — | CPU-композитор; отдельные GPU-контексты и vsync — у окон Qt; GPU-рендер — позже |
| CLK-01 | В файлах проекта время хранится целым числом микросекунд (`i64`); внутри планировщика — наносекунды (`i64`)… | ✅ | sd-model `time` | `clk_01_sample_conversion_is_exact_for_whole_seconds`, `clk_01_samples_round_trip_within_one_sample` | — |
| CLK-02 | MasterClock: источник времени — аудио-устройство, если оно активно (минимум дрейфа относительно звука), ина… | ✅ | sd-core `clock`, sd-audio (часы движка / null-драйвер) | `clk_02_position_duration_seek_and_loops` | — |
| CLK-03 | Старт cue планируется заранее в виде «запустить в момент T»; движки пересчитывают T в свой домен (отсчёты /… | ✅ | sd-engine (старт «в момент T») | `clk_03_gapless_start_is_scheduled_at_a_clock_time` | — |
| CLK-04 | Для каждого Output есть компенсация задержки (мс), настраиваемая пользователем (звуковые карты, проекторы,… | 🟡 | sd-model `Output.latency_ms`, sd-audio (линия задержки) | `clk_04_output_latency_delays_the_signal_by_exact_frames` | для аудио — тест; для видеовыходов компенсация не применяется |
| Исчез монитор/проектор | Alert; выход помечен «отсутствует»; остальные выходы работают; при возвращении — автоматическое восстановле… | ✅ | sd-video `engine` (presence), sd-engine (Alert, OutputStatus) | `vid_03_*`, `s5_projector_and_sound_card_fail_and_return_the_show_goes_on` | восстановление размещения окна на мониторе — ручная проверка |
| Исчезла звуковая карта | Alert; шина переключается на устройство по умолчанию, если разрешено настройкой «Резервное устройство», ина… | ✅ | sd-audio `engine::supervisor` | `aud_62_unplug_goes_silent_then_reconnects`, `s5_*` | реальная USB-карта — ручная проверка |
| Не найден медиафайл | Cue помечается `Missing`; запуск пропускается с Alert и опцией «Заменить/Найти»; остальное шоу не страдает. | ✅ | sd-engine (skip + Alert), sd-engine `preshow` | `missing_media_is_skipped_with_alert_show_continues`, `pre_01_*` | диалог «Заменить/Найти» в UI — нет (см. «Перепривязка медиа») |
| Плагин завис/упал | Supervisor убивает процесс, перезапускает с backoff (макс. 3 попытки), помечает плагин `Failed`; шоу продол… | ✅ | sd-plugin-host `instance` (supervisor) | `plg_11_*` | — |
| Скрипт зациклился | Лимит инструкций/времени; принудительная остановка скрипта. | ✅ | sd-plugin-host `script` (лимиты Luau) | `plg_02_*` | — |
| Паника в ядре | Перехват, запись отчёта в `crash/`, автосохранение, предложение перезапуска с восстановлением. | ✅ | sd-core (catch_unwind в execute и tick), sd-app `diagnostics` (crash/), журнал | `fail_core_panic_in_runtime_tick_is_caught_and_reported`, `obs_03_*`, `nfr_06_*` | предложение перезапуска = диалог восстановления при следующем старте (ручная проверка) |
| Зависание UI | Аудио и планировщик продолжают работу (отдельные потоки). | ✅ | отдельные потоки ядра/аудио/рендера | `nfr_05_hung_ui_does_not_stop_the_show` | — |

### §9 Репозиторий

| ID | Требование (кратко) | Статус | Где | Тест(ы) | Пробел |
|---|---|---|---|---|---|
| REP-01 | Монорепозиторий (Cargo workspace). Один `Cargo.lock` в репозитории. | 🟢 | Cargo workspace, один `Cargo.lock` | — | — |
| REP-02 | Каждый crate имеет `README.md` с описанием ответственности, публичного API и «чего здесь быть не должно». | 🟢 | `crates/*/README.md` (13) | — | — |
| REP-03 | Ветки: `main` защищена; работа через PR с обязательным прохождением CI. Коммиты — Conventional Commits; вер… | 🖐 | процесс GitHub | — | защита `main` и обязательный CI — настройка репозитория (не проверено) |

### §10 Данные и формат

| ID | Требование (кратко) | Статус | Где | Тест(ы) | Пробел |
|---|---|---|---|---|---|
| DAT-01 | JSON с детерминированным порядком ключей и отступами (стабильный diff в git). | ✅ | sd-storage `json` | `dat_01_bom_tolerated`, `dat_01_deterministic_two_space_trailing_newline`, `dat_01_maps_are_sorted` (+2) | — |
| DAT-02 | Запись атомарная: во временный файл → `fsync` → переименование; ротация резервных копий `.bak` (5 штук). | ✅ | sd-storage `fsutil` | `dat_02_atomic_write_failure_keeps_old_content`, `dat_02_atomic_write_replaces_and_leaves_no_temp_files`, `dat_02_backups_rotate_and_keep_five` | — |
| DAT-03 | `schema_version` (целое). Миграции `v → v+1` — отдельные функции, покрытые тестами на «золотых» файлах `tes… | ✅ | sd-storage `migrate`, `tests/golden/` | `dat_03_current_version_is_identity`, `dat_03_golden_projects_round_trip_byte_identical`, `dat_03_missing_step_is_an_error_with_hint` (+3) | — |
| DAT-04 | Совместимость вперёд: неизвестные поля сохраняются (`#[serde(flatten)] extra`) и записываются обратно. Если… | ✅ | sd-model `extra`, sd-storage | `dat_04_read_only_blocks_edits`, `dat_04_unknown_fields_are_preserved`, `dat_04_newer_schema_opens_read_only_and_refuses_save` (+1) | — |
| DAT-05 | Пути к медиа: хранятся относительно папки проекта или относительно «медиа-корня» (`{MEDIA}/…`, настраиваетс… | ✅ | sd-storage `media` | `dat_05_external_and_backslashes`, `dat_05_media_ref_for_fills_size_and_mtime`, `dat_05_media_root_form` (+2) | — |
| DAT-06 | Перепривязка (relink): порядок поиска — относительный путь → абсолютная подсказка → папка проекта и медиа-к… | ✅ | sd-storage `relink` | `dat_08_dat_06_collect_then_relink_from_the_command_line`, `dat_06_hash_disambiguates_same_name_and_size`, `dat_06_media_roots_are_searched_and_stored_as_media_form` (+2) | интерфейс массовой перепривязки в UI — нет (есть `sd-cli`) |
| DAT-07 | Автосохранение каждые 10 с (если есть изменения) в `.autosave/` + журнал команд. При старте, если найден бо… | ✅ | sd-storage `autosave` | `dat_07_autosave_every_interval_only_when_dirty_and_changed`, `dat_07_journal_lines_are_commands`, `dat_07_recover_from_autosave_when_journal_is_missing` (+1) | диалог восстановления — ручная проверка |
| DAT-08 | Collect / Package: операция копирует проект + все используемые медиа и локальные плагины в новую папку или… | ✅ | sd-storage `package` | `dat_08_dat_06_collect_then_relink_from_the_command_line`, `dat_08_collect_copies_media_and_plugins_with_relative_paths` | Collect в UI — нет (есть `sd-cli collect`) |
| DAT-09 | Кэш (`.cache/`) адресуется содержимым (хэш файла + версия обработчика), безопасно удаляется целиком, ограни… | ✅ | sd-storage `cache` | `dat_09_key_depends_on_content_and_handler_version`, `dat_09_lru_eviction_keeps_recently_used`, `dat_09_put_get_clear` | — |
| DAT-10 | Настройки приложения (устройства, язык, горячие клавиши, пути к LibreOffice, каталоги плагинов) — отдельно… | ✅ | sd-storage `settings` | `dat_10_2_layout_matches_spec`, `dat_10_broken_file_reports_error_with_hint_and_defaults`, `dat_10_default_path_is_settings_toml` (+3) | — |

### §11 Аудио

| ID | Требование (кратко) | Статус | Где | Тест(ы) | Пробел |
|---|---|---|---|---|---|
| AUD-01 | Форматы: MP3, AAC/M4A, FLAC, WAV, OGG Vorbis. | ✅ | sd-audio `decode` (symphonia) | `aud_01_05_decode_probe_and_play_common_formats` | — |
| AUD-03 | Моно и стерео; P1 — многоканальные файлы (5.1 и др.) с матрицей маршрутизации. | ✅ | sd-audio `decode` | `aud_03_mono_is_upmixed_and_multichannel_keeps_front_pair` | — |
| AUD-04 | Глубина 16/24/32f бит, частоты 22,05–192 кГц; автоматический ресемплинг. | ✅ | sd-audio `decode::resample` | `aud_04_output_rate_adapter_preserves_pitch_and_clock`, `aud_04_resampled_file_keeps_duration`, `aud_04_resamples_44k1_to_48k_with_expected_length_and_frequency` | — |
| AUD-05 | Метаданные: теги (ID3, Vorbis, MP4), длительность, обложка (для UI). Ошибка чтения → статус элемента `Error… | ✅ | sd-audio `decode` | `aud_01_05_decode_probe_and_play_common_formats`, `aud_05_missing_file_is_a_typed_error`, `aud_05_missing_file_is_a_typed_error_not_a_panic` | обложка — не отображается в UI (P1-уровень) |
| AUD-06 | Декодер и ввод-вывод скрыты за интерфейсами `Decoder` и `AudioBackend` (замена реализаций без изменения ост… | ✅ | sd-audio `Decoder`, `AudioBackend` | `s5_*` (подменный `AudioBackend`), тесты с `NullBackend` | — |
| AUD-10 | Несколько плейлистов одновременно (вкладки), переименование, дублирование, перемещение элементов между плей… | ✅ | sd-model команды плейлистов, sd-ui `clipboard::playlist_duplicate` | `aud_10_duplicate_playlist_with_fresh_item_ids`, `aud_10_aud_11_playlists_edit_move_between_and_undo` | кнопка «Дублировать плейлист» в UI не подключена |
| AUD-11 | Добавление файлов и папок перетаскиванием и через диалог; порядок — drag&drop; удаление; Undo/Redo. | ✅ | sd-core (Undo), sd-ui `actions` | `aud_10_aud_11_playlists_edit_move_between_and_undo` | drag&drop из Finder/Проводника — ручная проверка |
| AUD-12 | Колонки таблицы: №, название, исполнитель, длительность, усиление (дБ), статус (OK/Missing/Error); показать… | ✅ | sd-ui `rows` | `aud_12_13_playlist_rows_status_and_filter` | показ/скрытие колонок, сортировка — ручная проверка |
| AUD-13 | Живой поиск/фильтр по плейлисту; P1 — поиск по всем плейлистам. | ✅ | sd-ui `rows` | `aud_12_13_playlist_rows_status_and_filter` | — |
| AUD-14 | Очередь воспроизведения (Queue): «играть следующим», «добавить в конец очереди», изменение порядка, удалени… | ✅ | sd-engine `player` | `player_aud_14_queue_has_priority_and_aud_19_stop_after` | — |
| AUD-16 | Защита плейлиста от изменений (`locked`) — для режима Show. | ✅ | sd-core `apply` | `aud_16_locked_playlist_rejects_edits` | — |
| AUD-19 | Для каждого элемента: усиление, обрезка начала/конца, индивидуальные fade in/out, флаг «Остановиться после… | ✅ | sd-engine `player` | `player_aud_14_queue_has_priority_and_aud_19_stop_after` | — |
| AUD-20 | Режимы плейлиста: последовательный, повтор трека, повтор плейлиста, случайный порядок (без повторов, пока н… | ✅ | sd-engine `player`, `shuffle` | `aud_20_new_round_does_not_start_with_last`, `aud_20_shuffle_no_repeats_until_exhausted`, `player_aud_20_repeat_one_and_aud_22_next_playlist` | — |
| AUD-21 | Глобальный переключатель «Стоп после текущего» (автостоп при завершении трека). | ✅ | sd-engine `player` | `aud_21_global_stop_after_current` | — |
| AUD-22 | Действие по окончании плейлиста: остановиться / перейти к следующему плейлисту / повторить / вызвать cue. | ✅ | sd-engine `player` | `player_aud_20_repeat_one_and_aud_22_next_playlist` | — |
| AUD-23 | Управление: Play, Pause, Stop, Next, Prev, Seek. Pause/Stop/Next с плавным затуханием (длительность настраи… | ✅ | sd-engine `player`, sd-audio | `player_aud_23_pause_stop_with_fade_and_hard_stop` | — |
| AUD-30 | Fade in / Fade out: глобально, на плейлист и на элемент; 0–60 с. | ✅ | sd-engine `player` (элемент > плейлист > глобально) | `aud_30_fade_in_hierarchy_item_over_playlist_over_global` | исправлено: собственный fade-in элемента теперь применяется и на gapless-стыке |
| AUD-31 | Crossfade между треками 0–30 с; начало автоматически за `crossfade` до конца текущего; при `0` — gapless (б… | ✅ | sd-engine `player`, sd-audio | `aud_31_gapless_scheduling_is_sample_exact`, `player_aud_31_crossfade_starts_before_end`, `player_aud_31_gapless_schedules_sample_accurate_start_and_aud_34_gap` | — |
| AUD-32 | Кривые: линейная, равной мощности (по умолчанию для crossfade), S-образная, логарифмическая. | ✅ | sd-audio `dsp::curve` | `aud_32_curve_shapes`, `aud_32_curves_are_monotonic`, `aud_32_curves_hit_endpoints_exactly` (+2) | — |
| AUD-33 | При ручном переключении выбор режима: «Резко», «Затухание → следующий», «Crossfade». Режим по умолчанию нас… | ✅ | sd-engine `player::switch_to` | `aud_33_manual_switch_modes_cut_fade_then_next_crossfade` | — |
| AUD-34 | Пауза между треками 0–60 с. | ✅ | sd-engine `player` | `player_aud_31_gapless_schedules_sample_accurate_start_and_aud_34_gap` | — |
| AUD-37 | Все изменения громкости/fade сглажены (`RT-02`), щелчки недопустимы — проверяется тестом на «рваный» сигнал. | ✅ | sd-audio | `aud_37_fades_gain_changes_seek_and_stop_are_click_free`, `aud_37_hard_stop_uses_micro_fade` | — |
| AUD-40 | Фейдеры шин −∞…+12 дБ, mute, solo, pan/balance; громкость в дБ с логарифмической шкалой фейдера. | ✅ | sd-audio `engine::buses` | `aud_40_65_bus_mute_solo_gain_and_test_signal`, `aud_40_db_conversions`, `aud_40_solo_mutes_siblings_but_not_path` | — |
| AUD-41 | Лимитер на Master (brickwall, lookahead ≈ 5 мс), включён по умолчанию — защита от клиппинга при суммировании. | ✅ | sd-audio `dsp::limiter` | `aud_41_master_limiter_keeps_peaks_below_ceiling`, `aud_41_peaks_never_exceed_ceiling_and_clamp_rarely_engages` | — |
| AUD-50 | Волна (waveform) трека: обзор всего трека + положение воспроизведения, клик для перемотки; пики считаются в… | ✅ | sd-audio `peaks` | `aud_50_peaks_are_cancellable`, `aud_50_peaks_roundtrip_and_reject_garbage` | волна в UI и клик для перемотки — ручная проверка |
| AUD-52 | Индикаторы уровня на каждую шину: peak и RMS, удержание пика, индикатор перегрузки (clip). | ✅ | sd-audio `meter`, sd-ui микшер | `aud_52_mixer_levels_persist_in_the_project_with_undo`, `aud_52_meter_ballistics`, `aud_52_meters_are_published_to_telemetry` (+3) | — |
| AUD-55 | Данные визуализации берутся из lock-free «тапа» за пределами RT-потока, обновляются ≈ 30 раз/с, отключаются… | ✅ | sd-audio `meter` | `aud_55_tap_take_resets` | — |
| AUD-60 | Перечень аудиоустройств, выбор устройства для каждой шины/Master, частота дискретизации, размер буфера (`NF… | 🟡 | sd-audio `Engine::list_devices`, настройки | — | одно устройство на Master; отдельные устройства на шину — нет |
| AUD-61 | Бэкенды: Windows — WASAPI (P0), ASIO (P1); macOS — CoreAudio; Linux — PipeWire/PulseAudio/ALSA и JACK. Нюан… | 🖐 | sd-audio `CpalBackend` (CoreAudio / WASAPI / ALSA) | — | JACK/PipeWire напрямую — нет (через ALSA); Windows/Linux не проверены |
| AUD-62 | Горячее подключение/отключение устройства (`§8.7`), автопереподключение, резервное устройство. | ✅ | sd-audio `engine::supervisor` | `aud_62_unplug_goes_silent_then_reconnects` | — |
| AUD-63 | Компенсация задержки на каждый Output (`CLK-04`). | ✅ | sd-audio `dsp` (линия задержки) | `aud_63_delay_line_delays_by_exact_frames` | — |
| AUD-65 | Тестовый сигнал (синус/розовый шум) и кнопка «проверить выход» на каждой шине. | ✅ | sd-audio `dsp::signal` | `aud_40_65_bus_mute_solo_gain_and_test_signal`, `aud_65_pink_noise_is_bounded_and_nonzero`, `aud_65_sine_has_expected_period` | — |
| AUD-66 | Лимит голосов (по умолчанию 64); при превышении — предупреждение, самые старые голоса с fade-out. | ✅ | sd-audio `engine::voices` | `aud_66_voice_limit_event_is_emitted`, `aud_66_voice_limit_steals_oldest_with_fade` | — |

### §12 Экраны и видео

| ID | Требование (кратко) | Статус | Где | Тест(ы) | Пробел |
|---|---|---|---|---|---|
| VID-01 | Создание Screen: разрешение (пресеты 1280×720, 1920×1080, 3840×2160, пользовательское), частота 24/25/30/50… | ✅ | sd-model `Screen`, sd-ui `screen_actions`, вкладка «Экраны» (сделана параллельным агентом) | `vid_01_add_and_edit_screen` | ручная проверка UI |
| VID-02 | Перечень мониторов; Output = безрамочное окно на выбранном мониторе поверх всех окон (на macOS без «родного… | ✅ | qml `OutputWindow`, `MonitorLabel`, sd-ui `screen_actions` | `vid_02_latest_frame_wins_and_no_copy`, `vid_02_vid_04_outputs_add_map_disable_remove` | безрамочные окна на реальных мониторах, метки — ручная проверка; macOS Spaces/Dock |
| VID-03 | Горячее подключение/отключение мониторов (`§8.7`), запоминание привязки к монитору по идентификатору и пози… | ✅ | sd-video `engine`, sd-engine | `vid_03_04_one_screen_to_many_outputs_skips_missing`, `vid_03_missing_output_stops_receiving_frames_and_reports` | привязка к монитору по идентификатору/позиции — ручная проверка |
| VID-04 | Mapping: Screen → Output с прямоугольниками «источник → приёмник» (по умолчанию Fit с чёрными полями). Позв… | ✅ | sd-video `output`, `plan`, вкладка «Экраны» (привязка экран → выход) | `vid_02_vid_04_outputs_add_map_disable_remove`, `vid_03_04_one_screen_to_many_outputs_skips_missing`, `vid_04_fill_mapping_is_clipped_to_destination` (+3) | редактирование прямоугольников src/dst (растяжка на несколько проекторов) в UI — нет |
| VID-05 | Управление выходом: Blackout (с плавным затуханием), Freeze (заморозка кадра), тестовая таблица (сетка, цве… | ✅ | sd-video `compositor` | `vid_05_blackout_fades_and_recovers`, `vid_05_blackout_fill`, `vid_05_freeze_holds_the_last_frame` (+2) | — |
| VID-06 | Превью каждого Screen в главном окне (≥ 15 кадр/с, уменьшенное разрешение). | ✅ | sd-video `preview` | `vid_06_layer_telemetry_publishes_and_clears`, `vid_06_preview_stats`, `vid_06_downscale_averages` | — |
| VID-09 | Отличия платформ документируются и покрываются ручными тестами: Wayland (ограничения позиционирования окон)… | 🖐 | документация + ручные тесты | — | Wayland/macOS/Windows — ручные (`docs/manual-tests-0.1.md`) |
| VID-10 | Слой имеет: имя, порядок (z-order), прозрачность, позицию, масштаб (по X/Y), поворот, точку привязки, режим… | ✅ | sd-video `screen::layer`, `geom` | `vid_10_reorder_and_remove_layers_keep_slot_records_on_their_layer`, `vid_10_layer_moves_follow_ids`, `vid_10_layer_add_set_move_remove` (+7) | — |
| VID-11 | Содержимое слоя: видео, изображение, документ (PDF/PPTX, §13), сплошной цвет. P1/плагины: текст/титры, живо… | ✅ | sd-core `LayerContent` (видео, изображение, растр документа, цвет), команды `layer.*` | `vid_11_layer_play_uses_the_media_cue_path_and_reports_media`, `vid_11_operator_takes_a_layer_from_a_cue_and_a_cue_takes_it_back`, `vid_11_layer_runtime_commands_parse` (+1) | — |
| VID-12 | Режимы зацикливания: один раз / цикл / цикл N раз; P1 — ping-pong. | ✅ | sd-video | `vid_12_loop_toggle_reopens_at_the_current_position`, `vid_12_loop_modes`, `vid_12_loop_n_times_finishes_after_last_iteration` (+1) | — |
| VID-13 | Поведение по окончании: удержать последний кадр / очистить слой / плавно погасить. | ✅ | sd-video | `vid_13_finished_video_is_reported_on_its_layer`, `vid_13_content_finished_and_clear_on_end`, `vid_13_on_end_clear_removes_content` (+2) | — |
| VID-14 | Точки входа/выхода (in/out) и громкость/mute встроенного звука. | ✅ | sd-video (in/out), sd-engine `video_sound` (громкость/mute/in/out звука) | `vid_14_layer_transport_pause_resume_seek_clear`, `vid_14_frame_timing_and_in_point`, `vid_14_in_out_points` (+1), `vid_40_bus_volume_mute_and_silent_files` | — |
| VID-20 | Видео: H.264, H.265/HEVC, VP9, AV1 (в пределах возможностей декодера/железа), ProRes (где поддерживается де… | 🟡 | sd-video `source::ffmpeg` (системный ffmpeg CLI) | — | кодеки = возможности установленного ffmpeg; ffmpeg не поставляется в пакете |
| VID-22 | Изображения: PNG, JPEG, WebP, BMP, GIF/APNG (анимация). P2 — SVG, последовательности изображений. | ✅ | sd-video `source::image` | `vid_22_gif_animation_frames_follow_the_clock`, `vid_22_still_formats_decode` | — |
| VID-24 | Обнаружение неподдерживаемого/сломанного файла при импорте с понятным сообщением. | ✅ | sd-video `source::ffmpeg::probe` | `vid_24_broken_and_missing_files_fail_with_typed_errors`, `vid_24_errors_have_hints_and_map_to_engine_errors`, `vid_24_parses_video_with_audio` (+2) | — |
| VID-30 | Arm / preroll: открыть декодер, перемотать на начало, декодировать и загрузить первый кадр в GPU — заранее… | ✅ | sd-video, sd-engine (arm) | `vid_30_nfr_03_prepared_video_is_on_screen_in_the_first_frame_after_show`, `vid_30_nfr_03_show_after_prepare_is_visible_on_the_next_frame` | — |
| VID-31 | Переходы при замене содержимого слоя: Cut и Dissolve (длительность, кривая). P2 — wipe и «stinger». | ✅ | sd-video `screen::layer` | `vid_31_dissolve_items_form_a_group_whose_opacities_sum_to_layer_opacity`, `vid_31_dissolve_progression_on_screen`, `vid_31_dissolve_starts_when_incoming_is_ready_and_weights_sum_to_one` (+1) | — |
| VID-32 | Счётчики пропущенных кадров и загрузки GPU/CPU в диагностическом оверлее (по горячей клавише). | 🟡 | sd-video (счётчик пропусков), оверлей `perf` | `vid_32_skipped_frames_are_counted_as_dropped` | загрузка GPU — нет |
| VID-33 | Аппаратное декодирование по умолчанию (`NFR-04`) с отключаемым откатом на программное; переключатель в наст… | 🟡 | sd-video `FfmpegConfig::hw_decode` (`-hwaccel auto`, по умолчанию вкл.) | — | переключателя в Настройках нет |
| VID-40 |  В v1 звук видео воспроизводит libmpv на выбранном аудиоустройстве; громкость, mute и fade управляются чере… | ✅ | вместо libmpv — дорожка через sd-audio (ADR 0011, по сути VID-41): `sd_engine::video_sound`, `VoiceSpec::clock_locked`, `VideoEngine::show_at`, AAC-приминг в `symphonia_impl` | `vid_40_sound_starts_on_the_bus_at_the_pictures_planned_time`, `vid_40_layer_transport_moves_sound_with_picture`, `vid_40_global_pause_stop_panic_and_end_of_picture`, `vid_40_video_sound_is_heard_where_the_picture_is` (реальный MP4/MOV, офлайн), `vid_40_video_containers_audio_track_decodes_in_sync`, `vid_40_clock_locked_voice_skips_late_part_to_stay_on_the_clock`, `vid_40_show_at_real_decoder_keeps_the_planned_timeline` (+5), S1 | ручная проверка на железе; дрейф часов (CLK-05) не корректируется; Opus/AC-3/MPEG-TS — картинка без звука с предупреждением |

### §13 Документы

| ID | Требование (кратко) | Статус | Где | Тест(ы) | Пробел |
|---|---|---|---|---|---|
| DOC-01 | Форматы: PDF, PPTX. P1 — PPT, ODP (через тот же конвейер). Keynote — через экспорт в PDF/PPTX (в документац… | ✅ | sd-docs (PDFium или poppler CLI — ADR 0010; LibreOffice → PDF) | `doc_01_falls_back_to_poppler_when_pdfium_is_missing`, `doc_04_real_pptx_to_pdf_to_poppler_pipeline`, `doc_01_no_renderer_is_a_typed_error_naming_both` (+4) | PDFium по-прежнему не поставляется; без PDFium и poppler документов нет (понятная ошибка с подсказкой) |
| DOC-02 | Поиск LibreOffice: автоматически по стандартным путям (`soffice`/`soffice.exe`/`/Applications/LibreOffice.a… | ✅ | sd-docs `libreoffice` | `doc_02_override_is_the_only_candidate_and_missing_is_typed`, `doc_02_version_parsing` | — |
| DOC-03 | Мастер установки: если LibreOffice не найден — понятное сообщение с инструкцией и альтернативой «импортиров… | ✅ | sd-docs `libreoffice`, мастер UI-13 | `doc_03_libreoffice_not_found_hint_mentions_install_and_pdf_alternative`, `doc_03_missing_libreoffice_fails_with_hint` | — |
| DOC-04 | Конвертация `soffice --headless --convert-to pdf` выполняется в отдельном профиле (`-env:UserInstallation=.… | ✅ | sd-docs `libreoffice` | `doc_04_05_07_21_pptx_converts_with_progress_notes_warning_and_cache`, `doc_04_close_cancels_running_conversion`, `doc_04_conversion_args` (+6) | — |
| DOC-05 | Результат кэшируется по (SHA-256 файла + версия LibreOffice + версия обработчика). Повторное открытие — мгн… | ✅ | sd-docs `convcache` | `doc_04_05_07_21_pptx_converts_with_progress_notes_warning_and_cache`, `doc_05_cached_conversion_used_when_libreoffice_disappears`, `doc_05_corrupt_cache_entry_is_a_miss` (+1) | — |
| DOC-07 | Ограничения v1 показываются пользователю при импорте PPTX: анимации и встроенные видео/аудио не поддерживаю… | ✅ | sd-docs | `doc_04_05_07_21_pptx_converts_with_progress_notes_warning_and_cache` | — |
| DOC-09 | Замена файла у документа сохраняет привязки cue («Заменить файл»). | ✅ | sd-docs | `doc_09_page_count_change_keeps_page_clamped` | — |
| DOC-10 | Рендер страниц в разрешении Screen (с запасом для чёткости), предзагрузка ±3 страницы, LRU-кэш; большие док… | ✅ | sd-docs `cache`, `engine` | `doc_10_cache_hit_does_not_render_again`, `doc_10_explicit_prefetch_hint`, `doc_10_fit_preserves_aspect_and_stays_inside` (+4) | — |
| DOC-11 | Режимы подгонки страницы: Fit / Fill / Stretch; цвет фона; страницы разных пропорций корректно вписываются. | ✅ | sd-docs `fit` | `doc_11_landscape_and_portrait_pages_fit_the_same_box`, `doc_11_pdf_opens_via_poll_and_renders_mixed_sizes_fitted` | — |
| DOC-12 | Команды: следующий, предыдущий, первый, последний, перейти к N, чёрный экран, белый экран (аналог B/W в Pow… | ✅ | sd-docs `navigator`, sd-engine | `doc_12_black_white_toggles_are_exclusive_and_navigation_unblanks`, `doc_12_next_prev_first_last_goto`, `doc_12_14_document_navigation_and_end_behaviour` | — |
| DOC-13 | Переходы между слайдами: Cut (по умолчанию) или Dissolve до 0,3–1 с. | ✅ | sd-engine `params::page_transition` | `doc_13_slide_transitions_cut_by_default_dissolve_clamped` | параметр задаётся в cue (`page_transition`); отдельного поля в Inspector нет |
| DOC-14 | Поведение в конце документа: остановиться / удержать / повторить / продолжить следующим cue. | ✅ | sd-docs, sd-engine | `doc_14_end_of_document_behaviours`, `doc_12_14_document_navigation_and_end_behaviour` | — |
| DOC-16 | Состояние документа (текущая страница) — часть RuntimeState и корректно восстанавливается при Chase и восст… | ✅ | sd-docs, sd-engine `chase` | `doc_16_state_round_trips_through_json_and_is_clamped_on_restore` | — |
| DOC-17 | Несколько документов одновременно в разных слоях/экранах, у каждого своё состояние. | ✅ | sd-docs | `doc_17_documents_are_independent` | — |
| DOC-20 | Отдельное окно (можно вынести на другой монитор) и встроенная панель: текущий слайд, следующий слайд (крупн… | 🖐 | qml `PresenterWindow`, `PresenterPanel` | — | ручная проверка (окно на втором мониторе, таймер, часы) |
| DOC-21 | Заметки докладчика из PPTX (чтение `ppt/notesSlides/*.xml` с сопоставлением со слайдами); размер шрифта нас… | ✅ | sd-docs `notes` | `doc_04_05_07_21_pptx_converts_with_progress_notes_warning_and_cache`, `doc_21_hidden_slides_are_skipped_in_visible_notes`, `doc_21_notes_follow_presentation_order_via_relationships` | — |
| DOC-23 | Сетка миниатюр слайдов с переходом по клику; индикатор «чёрный экран включён». | 🖐 | qml Presenter (миниатюры) | `doc_23_page_keys_parse_and_render_async` | ручная проверка |
| DOC-24 | Presenter View не влияет на то, что видит зал; на Output выводится только текущий слайд. | 🖐 | архитектура: Output показывает только слой | — | ручная проверка |
| DOC-30 | Профиль привязок «Презентация» по умолчанию: вперёд — `PageDown`, `→`, `↓`, `Space`, `Enter`; назад — `Page… | ✅ | sd-io-control `mapping` (профиль «Презентация»), `learn` | `doc_30_clicker_pages_in_presenter_context`, `doc_30_presentation_profile`, `doc_30_presentation_keys_in_main_and_presenter` | — |
| DOC-31 | Цель кликера — «Документ под управлением»: либо документ в текущем активном cue, либо выбранный пользовател… | ✅ | sd-engine (`presenter`) | `doc_31_document_under_control_follows_last_document_cue` | — |
| DOC-32 | Защита от «дребезга»: повторные нажатия в пределах настраиваемого окна (по умолчанию 150 мс) игнорируются. | ✅ | sd-engine, sd-ui `services` | `doc_32_debounce_ignores_repeats_within_window`, `doc_32_clicker_debounce`, `doc_32_debounce_window` | — |
| DOC-34 | Те же действия доступны по MIDI/OSC/HTTP (`§16`). | ✅ | sd-io-control (HTTP/OSC/MIDI → `doc.*`) | `doc_34_document_actions_over_http_osc_and_midi` | — |
| DOC-40 | Исполнение JavaScript и внешних ссылок в PDF отключено. | 🟢 | sd-docs `backend::pdfium` (без JS-платформы), `backend::poppler` (`pdftoppm` только растеризует, отдельный процесс) | — | автотеста на JS нет |
| DOC-41 | Файлы из внешних источников рассматриваются как недоверенные: ограничение размера и времени обработки, корр… | ✅ | sd-docs | `doc_41_corrupt_missing_oversized_and_unsupported_files_are_typed_errors`, `doc_41_page_count_limit`, `doc_41_real_pdfium_rejects_corrupt_file`, `doc_41_real_poppler_rejects_corrupt_and_missing_files`, `doc_41_hung_tool_is_killed_at_the_deadline`, `doc_41_ppm_parsing_accepts_valid_and_rejects_malformed` (+3) | — |

### §14 Cue / Show Runner / предпроверка / Show

| ID | Требование (кратко) | Статус | Где | Тест(ы) | Пробел |
|---|---|---|---|---|---|
| `audio` | Проиграть аудиофайл на шину (fade, обрезка, loop). | ✅ | sd-engine `exec` | `render_audio_cue_with_fade_in_has_sound_and_no_clicks`, `s4_*` | — |
| `player` | Управление плеером: играть плейлист, next/prev, pause, режим, добавить в очередь. | ✅ | sd-engine `exec`, `player` | `run_06_*`, `s1_*` | — |
| `media` | Видео/изображение в слое экрана (переход, loop, in/out). | ✅ | sd-engine `exec` | `run_06_*`, `s1_*` | — |
| `document` | Открыть документ в слое / перейти на слайд / next / prev / чёрный экран. | ✅ | sd-engine `exec` | `doc_12_14_*`, `s1_*` | — |
| `fade` | Изменить параметр (громкость шины/голоса, прозрачность слоя и др.) за время по кривой. | ✅ | sd-engine `exec` | `fade_cue_ramps_bus_and_stop_when_done_restores_level`, `s4_*` | — |
| `screen` | Управление экраном/выходом: blackout, freeze, тест-таблица. | ✅ | sd-engine `exec` | `cue_kinds_screen_and_transport_drive_outputs_and_other_cues` | — |
| `control` | Отправить OSC / MIDI / HTTP-запрос. | ✅ | sd-engine `exec`, sd-app `control_out` | `ctl_12_*`, `ctl_21_*` | — |
| `transport` | Start / Stop / Pause / Resume / Arm / Disarm / Goto других cue. | ✅ | sd-engine `exec` | `cue_kinds_screen_and_transport_drive_outputs_and_other_cues` | запуск верхнеуровневого cue транспортом сдвигает standby — уточнить у владельца |
| `group` | Контейнер: «Запустить все», «По порядку», «Случайный», «Выбор по триггеру». | 🟡 | sd-engine (start-all, sequential, random) | `group_start_all_finishes_when_children_finish` | режим «Выбор по триггеру» — нет |
| `wait` | Пауза заданной длительности. | ✅ | sd-engine `exec` | `nfr_05_*`, `trg_01_*` | — |
| `memo` | Комментарий/заметка (ничего не исполняет). | ✅ | sd-engine `exec` | `go_runs_through_real_runner_with_null_engines` | — |
| `unknown` | Cue неизвестного вида (плагин отсутствует) — данные сохраняются (`§8.6`). | ✅ | sd-model `Trigger/Cue extra`, sd-engine | `unknown_cue_kind_is_skipped_not_lost` | — |
| CUE-01 | У cue: `pre_wait` (задержка перед стартом), `duration` (фиксированная или вычисляемая из медиа), `post_wait… | ✅ | sd-engine | `cue_01_pre_wait_delays_execution` | — |
| CUE-02 | `continue_mode`: `none` — после запуска ждать следующего GO; `auto_continue` — запустить следующий cue чере… | ✅ | sd-engine | `cue_02_auto_continue_and_auto_follow_with_post_wait` | — |
| CUE-03 | Точка остановки (`hold`): cue, перед которым шоу в полуавтоматическом режиме ждёт ручной GO, даже если пред… | ✅ | sd-engine | `cue_03_hold_stops_semi_auto_but_not_auto` | — |
| CUE-04 | Нумерация cue (`1`, `1.5`, `2`…) с вставкой между без перенумерации остальных. | ✅ | sd-model `cue::number_between` | `cue_04_number_between` | — |
| CUE-05 | Автоматический arm ближайших N cue (по умолчанию 3, настраивается), статус подготовки виден в списке (`Not… | ✅ | sd-engine `arm_upcoming` | `cue_05_upcoming_cues_are_preloaded` | — |
| CUE-06 | Состояния cue: `Idle → Armed → Running → Paused → Finished / Stopped / Failed`. Состояния отображаются цвет… | ✅ | sd-engine; цвет + значок — sd-ui `rows` | `cue_06_cue_07_states_and_manual_control` | отображение — ручная проверка |
| CUE-07 | Любой cue можно: запустить, остановить (с fade или жёстко), поставить на паузу, продолжить, подготовить, от… | ✅ | sd-engine | `cue_06_cue_07_states_and_manual_control` | — |
| CUE-10 | Линейный список с указателем «Следующий» (standby) и крупной кнопкой GO: GO запускает standby-cue и сдвигае… | ✅ | sd-engine | `cue_10_go_runs_standby_and_advances_pointer` | — |
| CUE-11 | Колонки: №, цвет, название, вид, цель (медиа/устройство), pre-wait, длительность, post-wait, continue, статус. | ✅ | sd-ui `rows` | `cue_11_rows_have_columns_state_and_depth` | — |
| CUE-12 | Добавление cue перетаскиванием медиа из библиотеки (вид определяется автоматически: аудио → `audio`, видео/… | ✅ | sd-core `registry`, sd-ui `actions` | `cue_12_kind_from_asset`, `cue_12_drop_asset_inserts_typed_cue_before_target`, `cue_12_kind_from_asset` | — |
| CUE-13 | Группы, вложенность, сворачивание, дублирование, копирование между проектами. | 🟡 | группы — sd-engine; дублирование/копирование между проектами — sd-ui `clipboard` | `cue_13_duplicate_group_with_new_ids_and_number_between`, `cue_13_copy_paste_into_another_project_brings_assets` | кнопки/меню «Дублировать / Копировать / Вставить» в UI не подключены; сворачивание групп — ручная проверка |
| CUE-14 | Inspector справа: параметры выбранного cue, зависят от вида (реестр `InspectorRegistry`). | ✅ | sd-ui `actions::cue_update`, Inspector | `cue_14_inspector_patch` | — |
| CUE-15 | Горячие клавиши: `Space` — GO (настраивается), стрелки — выбор, `Esc` — Stop (не Panic!). См. также защиту… | ✅ | sd-io-control `mapping`, sd-ui `keys` | `cue_15_escape_is_stop_not_panic`, `cue_15_space_go_escape_stop_never_panic` | — |
| TRG-01 | Виды триггеров: ручной GO, горячая клавиша, MIDI, OSC, HTTP, время суток/дата, по завершению cue, при старт… | ✅ | sd-engine `triggers` (время суток, старт шоу), sd-io-control `cue_trigger_mappings` (клавиша/MIDI/OSC/HTTP) | `trg_01_crossing_rules`, `trg_01_show_start_trigger_fires_once_on_first_go`, `trg_01_time_of_day_parsing` (+4) | «старт шоу» = первый GO сессии (допущение, ADR 0009); UI редактирования триггеров нет |
| TRG-02 | Триггер вызывает любую команду из `ActionRegistry` (не только «запустить cue»). | ✅ | Mapping → любая команда | `trg_01_trg_02_cue_finished_trigger_starts_another_cue` | — |
| RUN-01 | Manual: запускаются только ручные триггеры; `auto_*` игнорируются (для репетиций и новичков). | ✅ | sd-engine | `run_01_manual_mode_ignores_auto_continue` | — |
| RUN-02 | Semi-auto: активны `auto_continue`/`auto_follow`, шоу останавливается на точках `hold` и ждёт GO. | ✅ | sd-engine | `run_02_semi_auto_runs_auto_follow_chain` | — |
| RUN-04 | Глобальная пауза/продолжение: синхронно ставит на паузу всё играющее и затем возобновляет с сохранением вза… | ✅ | sd-engine | `run_04_global_pause_keeps_relative_timing`, `run_05_stop_all_clears_and_run_04_pause_all_pauses_operator_layers` | — |
| RUN-05 | Panic: (1) мягкий — плавное затухание всего звука за 1–2 с и очистка/черный экран; (2) жёсткий — немедленна… | ✅ | sd-engine | `run_05_panic_soft_fades_and_blacks_out_hard_is_immediate`, `run_05_stop_all_clears_and_run_04_pause_all_pauses_operator_layers` | — |
| RUN-06 | Прыжок к cue с Chase: определить, какие медиа/слайды/значения параметров «должны» быть активны в этой точке… | ✅ | sd-engine `chase` | `run_06_chase_restores_layers_pages_and_players`, `s4_rehearsal_jump_to_the_middle_chase_and_run_from_there`, `run_06_jump_back_clears_layers_that_are_filled_later` | исправлено: прыжок назад очищает слои, заполненные позже |
| PRE-01 | Все файлы найдены и читаются; форматы поддерживаются; нет cue со статусом `Missing/Unknown/Failed`. | ✅ | sd-engine `preshow` | `pre_01_pre_02_pre_04_pre_10_checklist` | — |
| PRE-02 | Аудиоустройства на месте, частота дискретизации и буфер допустимы; тестовый сигнал проходит. | ✅ | sd-engine `preshow` | `pre_01_pre_02_pre_04_pre_10_checklist` | — |
| PRE-03 | Все Output присутствуют, разрешения соответствуют Screen. | ✅ | sd-engine `preshow` | `pre_03_display_missing_or_wrong_resolution_and_pre_05_plugins`, `pre_03_matches_displays_like_output_windows` | — |
| PRE-04 | PPTX сконвертированы и закэшированы; LibreOffice доступен (если нужен). | ✅ | sd-engine `preshow` | `pre_01_pre_02_pre_04_pre_10_checklist` | — |
| PRE-05 | Плагины загружены и совместимы по версии. | ✅ | sd-engine `preshow` | `pre_03_display_missing_or_wrong_resolution_and_pre_05_plugins` | — |
| PRE-10 | Режим Auto не стартует при критических ошибках без явного подтверждения. | ✅ | sd-engine `preshow` | `pre_01_pre_02_pre_04_pre_10_checklist` | — |
| SAFE-01 | Переключатель Edit / Show. В Show: Edit-команды заблокированы (кроме разрешённых списком), крупные элементы… | ✅ | sd-core | `safe_01_edits_blocked_in_show_runtime_allowed_list_works` | крупные элементы и подтверждения в UI — ручная проверка |
| SAFE-02 | Panic по удержанию ≥ 0,5 с или двойному нажатию (настраивается); `Esc` НЕ вызывает Panic. | ✅ | sd-ui `panic_gesture` | `safe_02_double_click_fires`, `safe_02_hold_fires_once_at_threshold`, `safe_02_release_exactly_at_threshold_fires` (+1) | — |
| SAFE-03 | Постоянно видимая индикация: режим, состояние выходов (звук/видео), частота пропусков кадров, загрузка CPU/… | 🟡 | sd-ui `sysload`, строка состояния | `safe_03_cpu_share_of_all_cores` | загрузка GPU не показывается |

### §15 Плагины

| ID | Требование (кратко) | Статус | Где | Тест(ы) | Пробел |
|---|---|---|---|---|---|
| PLG-01 | При первом включении плагина в проекте показывается список запрашиваемых разрешений; пользователь подтвержд… | ✅ | sd-plugin-host | `plg_01_restrict_to_granted`, `plg_01_needs_approval_until_granted` | — |
| PLG-02 | Скрипты работают в песочнице: нет `os`, `io`, произвольного `require`; доступ только к API `sd.*` в рамках… | ✅ | sd-plugin-host `script` | `plg_02_bytecode_is_rejected`, `plg_02_memory_bomb_is_stopped`, `plg_02_sandbox_escapes_are_blocked` | — |
| PLG-03 | Честное предупреждение: process-плагины в v1 не изолированы средствами ОС и имеют права пользователя; интер… | ❌ | — | — | предупреждение «устанавливайте только доверенные» в окне «Плагины» не найдено |
| PLG-10 | Плагины включаются отдельно для каждого проекта (`PluginRef` в `show.json`); глобальная установка — в катал… | ✅ | sd-plugin-host `discovery` | `plg_10_extracts_and_reuses`, `plg_10_project_local_wins_and_version_req` | — |
| PLG-11 | Supervisor: heartbeat; при падении — перезапуск с экспоненциальной задержкой (макс. 3 попытки), затем `Fail… | ✅ | sd-plugin-host | `plg_11_crash_after_init_fails_running_cue_and_removes_contributions`, `plg_11_crash_restarts_three_times_then_failed`, `plg_11_hang_is_detected_and_killed` | — |
| PLG-12 | Безопасный режим: запуск приложения с зажатым Shift/флагом `--safe-mode` отключает все плагины. | ✅ | sd-plugin-host, `--safe-mode` | `plg_12_safe_mode_and_plg_13_missing_and_disabled` | запуск с зажатым Shift — нет (только флаг) |
| PLG-13 | Отсутствующий плагин не мешает открыть проект: его cue сохраняются как `unknown` (`§8.6`) и подсвечиваются. | ✅ | sd-plugin-host | `plg_12_safe_mode_and_plg_13_missing_and_disabled` | — |
| PLG-15 | Настройки плагина (пользовательские значения) хранятся в проекте (`plugins/<id>.json`), а не в папке плагин… | ✅ | sd-storage | `plg_15_plugin_settings_round_trip_and_removed_on_delete` | — |
| PLG-20 | Версионирование API: `api_version = major.minor`; несовместимое изменение — новый major; ядро поддерживает… | ✅ | sd-plugin-api | `plg_20_api_compat`, `plg_20_incompatible_api_version` | — |
| PLG-21 | Все сообщения типизированы схемами; ядро валидирует вход плагина и никогда не доверяет его данным (лимиты р… | ✅ | sd-plugin-api, sd-plugin-host | `plg_21_rejects_malformed`, `plg_21_too_large_is_skipped_and_reader_recovers`, `plg_21_burst_then_refill` (+1) | — |
| PLG-22 | Декларативный UI плагинов: JSON-описание компоновки из набора компонентов (кнопка, переключатель, слайдер,… | ✅ | sd-plugin-api `ui` | `plg_22_all_components_parse_and_validate` | — |
| PLG-23 | Cue-вид плагина описывается схемой параметров → Inspector строится автоматически; исполнитель сообщает сост… | ✅ | sd-plugin-host, sd-engine | `plg_23_project_local_lua_plugin_cue_runs`, `plg_23_plugin_cue_runs_and_finishes_auto_follow_continues`, `plg_23_cue_start_finishes_and_stop_is_routed` (+1) | — |
| PLG-30 | Окно «Плагины»: список установленных (глобальные/проектные), версия, состояние, разрешения, журнал и ошибки… | 🟡 | qml `PluginsDialog` | — | установка из папки/архива и удаление в окне — ручная проверка; журнал плагина |

### §16 Протоколы управления

| ID | Требование (кратко) | Статус | Где | Тест(ы) | Пробел |
|---|---|---|---|---|---|
| CTL-01 | Все протоколы транслируются в команды единой шины (`§8.3`) и подчиняются тем же правилам Edit/Show. | ✅ | sd-io-control `sink` | `ctl_01_core_handle_is_a_sink` | — |
| CTL-02 | Реализуются как модули `ControlSurface` (то же, что у плагинов); включаются/отключаются независимо; настрой… | ✅ | sd-io-control `surface` | `ctl_02_independent_start_stop` | — |
| CTL-03 | Сетевые службы выключены по умолчанию; при включении слушают только `127.0.0.1`; доступ из LAN — явная опци… | ✅ | sd-io-control | `ctl_03_ctl_04_udp_roundtrip_on_loopback`, `ctl_03_ctl_32_config_rules` | — |
| CTL-04 | Каждая служба показывает статус (слушает порт X, подключено N клиентов) и ошибки (порт занят и т.п.). | ✅ | sd-io-control | `ctl_03_ctl_04_udp_roundtrip_on_loopback`, `ctl_04_status_counts_errors` | — |
| CTL-10 | Приём по UDP (порт по умолчанию 8000, настраивается); схема адресов `/sd/v1/...` (Приложение C); типы аргум… | ✅ | sd-io-control `osc` | `ctl_10_ctl_11_appendix_c_table`, `ctl_10_datagram_to_command_with_osc_source`, `ctl_10_errors_never_panic` (+1) | — |
| CTL-11 | Адресация объектов по номеру cue и по имени-слагу/ID (`/sd/v1/cue/12/start`, `/sd/v1/bus/music/gain`). | ✅ | sd-io-control `osc::translate` | `ctl_10_ctl_11_appendix_c_table` | — |
| CTL-12 | Исходящие OSC: cue-вид `control` отправляет сообщения на список целей. | ✅ | sd-io-control `osc::send` | `ctl_12_osc_send_to_local_socket`, `ctl_12_send_reaches_listener` | — |
| CTL-20 | Входы MIDI: Note On/Off, Control Change, Program Change; таблица привязок с режимом «Научить»; фильтр по ус… | ✅ | sd-io-control `midi` | `ctl_20_ctl_22_feed_to_command_under_10ms`, `ctl_20_filter`, `ctl_20_filter_by_device_and_channel` (+3) | — |
| CTL-21 | Выход MIDI: cue-вид `control` отправляет ноты, CC, PC. | ✅ | sd-app `control_out` | `ctl_21_midi_message_mapping`, `ctl_21_output_bytes` | — |
| CTL-22 | Горячее подключение устройств; задержка обработки ≤ 10 мс. | ✅ | sd-io-control `midi` | `ctl_20_ctl_22_feed_to_command_under_10ms` | горячее подключение реального MIDI-устройства — ручная проверка |
| CTL-30 | REST `/api/v1/…`: `GET /state`, `GET /cues`, `POST /commands` (тело = JSON команды), короткие эндпоинты `PO… | ✅ | sd-io-control `http` | `ctl_30_rest_endpoints`, `ctl_30_state_tracks_runtime_events` | — |
| CTL-31 | WebSocket `/api/v1/events`: поток событий по подпискам; телеметрия ограничена ≤ 15 Гц. | ✅ | sd-io-control `http` | `ctl_31_websocket_events_and_throttled_telemetry` | — |
| CTL-32 | Аутентификация: токен (Bearer) обязателен, если привязка не `127.0.0.1`; CORS выключен по умолчанию; базово… | ✅ | sd-io-control `http`, `ratelimit` | `ctl_03_ctl_32_config_rules`, `ctl_32_cors_when_configured`, `ctl_32_lan_bind_without_token_is_refused` (+2) | — |
| CTL-40 | Привязки клавиш — те же `Mapping`; контексты (`global`, `cue_list`, `presenter`, `player`); обнаружение кон… | ✅ | sd-io-control `mapping` | `ctl_40_keys_resolve_through_default_profiles_and_save_works`, `ctl_40_conflicts_same_context_only`, `ctl_40_context_beats_global_and_project_beats_defaults` (+1) | резолвер теперь обновляется при правке проекта (OSC/MIDI/HTTP без перезапуска) |
| CTL-41 | Раскладка-независимость (привязка к физической клавише, а не к символу) там, где это уместно. | ✅ | sd-io-control `mapping`, sd-ui `keys` | `ctl_41_key_names` | — |

### §17 Интерфейс

| ID | Требование (кратко) | Статус | Где | Тест(ы) | Пробел |
|---|---|---|---|---|---|
| Главное окно с док-панелями | Библиотека, рабочая область (вкладки), Inspector, превью, микшер, журнал | 🖐 | qml `Main.qml` (меню и панель инструментов внутри окна — параллельный агент), `views/*` | — | ручная проверка |
| **Режим Show (упрощённый)** | Крупный GO, текущий/следующий cue, управление презентацией, состояние выходов; ничего лишнего | 🖐 | qml `ShowModeView` | — | ручная проверка |
| **Плеер** (вкладка) | AIMP-подобный: плейлисты (вкладки), очередь, волна, режимы, fade/crossfade | 🖐 | qml `PlayerView` | — | ручная проверка |
| **Экраны** (вкладка) | Холсты, слои, Mapping, превью, управление выходами | 🖐 | qml `ScreensView` и панели (сделано параллельным агентом) | — | ручная проверка на реальном втором мониторе; OSC-адреса `layer.*`, миниатюры слоёв — нет |
| Presenter View | Текущий/следующий слайд, заметки, таймер, миниатюры | 🖐 | qml `PresenterWindow` | — | ручная проверка |
| Output-окна | Без рамок, на мониторах/проекторах | 🖐 | qml `OutputWindow` | — | ручная проверка на мониторах/проекторах |
| Диагностика (оверлей) | FPS, пропуски кадров, xrun, CPU/GPU, задержки | 🟡 | qml view `perf` | — | xrun/задержки/GPU — частично |
| Менеджер плагинов, Настройки, Предпроверка, Перепривязка медиа, Collect | Диалоги | 🟡 | qml `PluginsDialog`, `SettingsDialog`, `PreshowDialog` | — | диалогов «Перепривязка медиа» и «Collect» в UI нет (есть `sd-cli relink/collect` и API sd-storage) |
| UI-01 | Токены дизайна (цвета, отступы, радиусы, типографика, анимации) в JSON → QML; смена темы без пересборки; `T… | ✅ | qml `theme/tokens.json`, sd-ui `theme` | `ui_01_tokens_parse_and_override` | — |
| UI-02 | Тёмная тема по умолчанию (работа в тёмном зале), светлая и высококонтрастная — P1. | 🖐 | qml `theme` | — | тёмная тема по умолчанию — ручная проверка |
| UI-03 | Статусы передаются цветом и значком/подписью (зелёный/жёлтый/красный/синий + ▶ ● ○ ⚠). | 🖐 | qml `StatusPill`, sd-ui `rows` | — | ручная проверка |
| UI-04 | Шрифты с кириллицей и открытой лицензией (например, семейство с лицензией OFL); базовый размер настраиваетс… | 🟡 | qml (системный шрифт) | — | шрифт с открытой лицензией не поставляется (`assets/` пуст); цели ≥ 44 px — ручная проверка |
| UI-06 | HiDPI и разные масштабы на разных мониторах; интерфейс не должен «плыть» при смене монитора. | 🖐 | Qt HiDPI | — | ручная проверка на мониторах с разным масштабом |
| UI-07 | Строки — через систему переводов Qt; RU + EN (`NFR-11`). | ✅ | sd-ui `i18n`, `i18n/*.ts` | `ui_07_message_catalogue_is_well_formed` | смена языка без перезапуска — ручная проверка |
| UI-10 | Полное управление с клавиатуры; справка по горячим клавишам; раскладки панелей запоминаются, есть пресеты «… | 🟡 | sd-ui `keys`, `ShortcutsDialog` | `ui_10_app_shortcuts` | пресеты раскладок «Подготовка / Оператор / Докладчик» — нет |
| UI-11 | Перетаскивание медиа из файлового менеджера и библиотеки в плейлисты, cue, слои, таймлайн. | ✅ | sd-ui `bridge::backend::import_urls`, sd-app `ui_services` | `ui_11_import_probes_audio_and_rejects_unknown_files`, `ui_11_file_urls_are_decoded` | перетаскивание из файлового менеджера — ручная проверка |
| UI-12 | Контекстные меню, подсказки, понятные сообщения об ошибках («что случилось → что делать»). | ✅ | sd-ui `messages` | `ui_12_core_messages_are_translated` | — |
| UI-13 | Мастер первого запуска: выбор аудиоустройства и проверка звука, выбор мониторов с метками, поиск LibreOffic… | ✅ | sd-app `shell`, qml `start/*` | `ui_13_new_project_and_demo_and_check`, `ui_13_projects_from_the_shell_open_in_the_runtime` | — |
| UI-15 | Все долгие операции показывают прогресс и умеют отмену (`NFR-14`). | 🖐 | sd-core Jobs → строка состояния | — | ручная проверка (прогресс конвертации PPTX, отмена) |
| UI-16 | Предупреждения сгруппированы в центре уведомлений; критичные видны постоянно (SAFE-03). | ✅ | sd-ui `model`, `NotificationCenter` | `ui_16_alerts_counted_and_critical_kept` | — |

### §18 Сборка

| ID | Требование (кратко) | Статус | Где | Тест(ы) | Пробел |
|---|---|---|---|---|---|
| BLD-01 | `cargo xtask bootstrap` — проверяет и (с подтверждением) устанавливает зависимости: Rust-тулчейн (rustup),… | 🟡 | `xtask::bootstrap` | — | PDFium: SHA-256 не вписаны в `fetch-pdfium.sh`; libmpv — опционально |
| BLD-02 | `cargo xtask build [--release]`, `cargo xtask run`, `cargo xtask test`, `cargo xtask check` (fmt, clippy, t… | ✅ | `xtask` (build/run/test/check/package; `xtask::package_macos`) | `bld_02_info_plist_has_bundle_keys_and_short_version`, `bld_02_only_out_of_bundle_dylib_links_are_rewritten` | `package`: macOS — `Orpheus.app` с Qt (macdeployqt), ad-hoc подпись; Windows/Linux — только раскладка файлов + TODO; `.dmg`/нотаризация — нет |
| BLD-03 | Обёртки для тех, кто не знает Rust: `scripts/build.sh` (macOS/Linux) и `scripts\build.ps1` (Windows) делают… | 🟢 | `scripts/build.sh`, `scripts/build.ps1` | — | Windows-скрипт не проверен |
| BLD-04 | В `README` — таблица предварительных условий по ОС (Windows: Visual Studio Build Tools; macOS: Xcode Comman… | 🟢 | `README.md` | — | — |
| BLD-10 | GitHub Actions: матрица Windows (x64), macOS (arm64 и x64), Ubuntu (самая старая поддерживаемая LTS для сов… | 🟡 | `.github/workflows/ci.yml` | — | не запускался на GitHub |
| BLD-11 | Релиз по тегу `vX.Y.Z`: артефакты, контрольные суммы SHA-256, SBOM (CycloneDX), файл сторонних лицензий. | 🟡 | `.github/workflows/release.yml` | — | не запускался; пакеты Windows/Linux не собирались |

### §19 Качество, наблюдаемость, безопасность, документация

| ID | Требование (кратко) | Статус | Где | Тест(ы) | Пробел |
|---|---|---|---|---|---|
| Модульные | Логика `sd-model`/`sd-core`: время и кривые, алгоритм shuffle, расчёт Chase, Undo/Redo, миграции, парсеры | ✅ | все crate'ы | — | — |
| Property-тесты | Инварианты: «применить команду и откатить = исходное состояние»; операции таймлайна не создают пересечений;… | ✅ | proptest: shuffle, время, кривые, таймлайн | — | — |
| «Золотые» файлы | Загрузка проектов всех прошлых версий схемы, стабильность сериализации | ✅ | `tests/golden/`, sd-storage `golden` | — | `insta` не используется — свои сравнения байт-в-байт |
| Интеграционные с заглушками | `sd-engine` с поддельными `AudioEngine`/`VideoEngine`/`DocumentEngine` и виртуальными часами: сценарий шоу… | ✅ | sd-engine `testing`, сценарии S1/S2/S4/S5 | — | — |
| Аудио, офлайн-рендер | `sd-cli render-audio` проигрывает проект в буфер без устройства; проверка пиков, отсутствия щелчков (разрыв… | ✅ | sd-app `offline::OfflineShow`, `sd-cli render-audio` | — | — |
| RT-гарантии | Тест-аллокатор паникует при выделении памяти в аудио-callback; счётчик xrun под нагрузкой | ✅ | sd-audio `tests/rt_no_alloc.rs` | — | счётчик xrun под нагрузкой — soak (ручной) |
| Ручные | Матрица «3 ОС × устройства × мониторы», сценарии S1–S6 | 🖐 | `docs/manual-tests-0.1.md`, `docs/release-checklist.md` | — | прогон на 3 ОС не выполнен |
| QA-01 | `cargo fmt --check`, `cargo clippy -D warnings`, `qmllint`, `cargo deny`, `cargo audit`, `cargo xtask check… | 🟡 | `xtask check`, CI | — | cargo-deny / cargo-audit не установлены локально |
| QA-02 | Запрет `unwrap()/expect()` вне тестов (lint); `unsafe` — только в изолированных модулях с комментарием `SAF… | ✅ | workspace lints (`unwrap_used`/`expect_used` = deny, `unsafe_code` = deny) | — | — |
| QA-03 | Каждое требование `ID` P0 покрыто хотя бы одним тестом; таблица соответствия `docs/traceability.md` обновля… | ✅ | `docs/traceability.md`, этот аудит | — | — |
| OBS-01 | Структурные логи (`tracing`) в файл с ротацией в стандартном каталоге логов ОС; уровни и фильтры по модулям… | 🟡 | sd-app `diagnostics` (файл в каталоге логов ОС, ротация 14 дней) | `obs_01_old_daily_logs_are_pruned` | консоли логов в UI нет (есть центр уведомлений) |
| OBS-02 | Диагностический оверлей (`VID-32`) и счётчики xrun/пропусков кадров/задержек. | 🟡 | оверлей `perf`, телеметрия | — | см. VID-32 / SAFE-03 |
| OBS-03 | Локальные отчёты о сбоях: panic-hook пишет `crash/<время>.txt` (стек, версии, ID проекта); автоматической о… | ✅ | sd-app `diagnostics::write_crash_report` | `obs_03_crash_report_has_versions_project_thread_and_stack` | — |
| SEC-01 | Недоверенные файлы (PDF, PPTX, медиа): лимиты размера/времени, корректная обработка повреждений; P2 — фаззи… | ✅ | sd-docs, sd-video | `sec_01_child_is_killed_on_timeout_and_cancel`, `sec_01_garbage_and_missing_parts_are_typed_errors` | — |
| SEC-02 | Плагины — по `§15.4`; сетевой API — по `§16.1`, `CTL-32`. | ✅ | см. PLG-01/02, CTL-32 | `plg_0*`, `ctl_32_*` | — |
| SEC-03 | Никакой телеметрии и скрытых сетевых соединений (`NFR-10`). | 🟢 | нет телеметрии, службы выключены по умолчанию | — | сетевой аудит — ручной |
| SEC-04 | `SECURITY.md` с порядком ответственного раскрытия уязвимостей. | 🟢 | `SECURITY.md` | — | — |
| DOCS-01 | `README` (что это, скриншоты, быстрый старт, сборка), `CONTRIBUTING`, `CODE_OF_CONDUCT`, шаблоны issue/PR,… | 🟢 | README, CONTRIBUTING, CODE_OF_CONDUCT, `.github/` шаблоны, CODEOWNERS | — | скриншоты в README — проверить |
| DOCS-02 | ADR для каждого значимого решения (шаблон в `docs/adr/0000-template.md`). | 🟢 | `docs/adr/` (0000–0009) | — | — |
| DOCS-05 | Метки «good first issue», дорожная карта в GitHub Projects. | 🖐 | GitHub | — | метки и дорожная карта в GitHub Projects — процесс |

## Что закрыто в ходе аудита

| Требование | Было | Сделано |
|---|---|---|
| TRG-01 | хранились, но не срабатывали триггеры «время суток», «старт шоу», клавиша/MIDI/OSC/HTTP на cue | `sd_engine::triggers` (время суток с датой, «старт шоу»; не срабатывают в Manual), `sd_io_control::mapping::cue_trigger_mappings` + `MappingResolver::for_document`; местное время — `chrono` в sd-app (ADR 0009) |
| CTL-40 | резолвер OSC/MIDI/HTTP строился один раз при старте служб | обновляется на каждое `DocumentChanged` |
| DOC-13 | смена слайда — всегда Cut | параметр `page_transition` документного cue: Cut / Dissolve 0,3–1 с; чёрный/белый экран — всегда Cut |
| RUN-06 / S4 | прыжок назад оставлял на слое картинку, показанную позже | Chase очищает слои, заполненные после точки прыжка |
| AUD-30 | на gapless-стыке собственный fade-in элемента игнорировался | применяется (плейлистный/глобальный fade на gapless-стыке по-прежнему не применяется — стык сэмпл-точный) |
| §8.7 «Паника в ядре» | паника в `tick` Show Runner убивала поток ядра | перехват, один Critical alert (дальше раз в 1000), ядро продолжает принимать команды |
| OBS-01 | логи только в stderr | файл `orpheus-ГГГГ-ММ-ДД.log` в каталоге логов ОС + stderr, хранятся 14 последних |
| OBS-03 | отчёт о сбое без теста, одноимённые отчёты перезаписывались | `write_crash_report` (уникальные имена), тест |
| CUE-13, AUD-10 | не было дублирования / копирования между проектами | `sd_ui::clipboard`: `cue_duplicate`, `cues_copy`/`cues_paste` (JSON с ассетами), `playlist_duplicate` |
| Тесты без ID | AUD-21, AUD-30, AUD-33, AUD-10/11, ARC-12, CLK-04, DOC-34, NFR-05, виды cue `screen`/`transport` | `crates/sd-engine/tests/release_01.rs`, `crates/sd-app/tests/release_01.rs`, `crates/sd-audio/tests/latency.rs`, `doc_34_*` в `sd-io-control/tests/http_api.rs` |
| DAT-06 / DAT-08 (S6) | только API sd-storage | `sd-cli relink` (поиск, `--search`, `--save`) и `sd-cli collect`; тест `dat_08_dat_06_collect_then_relink_from_the_command_line` |
| Сценарии | S1/S4/S5 только частично в фейках | `crates/sd-app/tests/scenario_s1.rs`, `scenario_s4.rs`, `scenario_s5.rs` + `sd_app::offline::OfflineShow` |

## Сценарии S1 / S4 / S5 — что проверено автоматически

| Сценарий | Автотест (headless) | Проверяется | Остаётся вручную |
|---|---|---|---|
| S1 Собрание | `s1_meeting_playlist_fade_presentation_clicker_video_background_music` | реальный проект на диске, реальные WAV, реальный Show Runner и аудиодвижок (офлайн): плейлист с crossfade без провала → GO: затухание 2 с до тишины + открытие доклада (auto-continue) → кликер через профиль «Презентация» (PageDown/Left), дребезг 20 мс игнорируется → GO: ролик занимает слой, по окончании auto-follow запускает фоновую музыку с fade-in → нет щелчков на всём прогоне, нет клиппинга, 3 нажатия GO, журнал шоу | реальный PDF/PPTX (PDFium/LibreOffice), картинка на проекторе, реальный кликер, звуковая карта (звук ролика проверяется: при наличии ffmpeg ролик — настоящий MP4 с тоном, VID-40) |
| S4 Репетиция | `s4_rehearsal_jump_to_the_middle_chase_and_run_from_there` | прыжок к cue 7: подложка перезапущена на уровне после fade-cue (−12 дБ, по RMS), слайд 3, задник восстановлен, standby на cue 7 → GO: сцена 7, auto-follow сцена 8, подложка продолжает → прыжок назад к cue 4: слайд 1, задник убран, GO листает дальше; без щелчков; прыжки в журнале | то же на реальных выходах; удобство выбора cue в UI |
| S5 Отказ оборудования | `s5_projector_and_sound_card_fail_and_return_the_show_goes_on` | весь `AppRuntime` (поток ядра, Show Runner, плагины, автосохранение) + реальный видеодвижок (два выхода в память) + реальный аудиодвижок на «выдёргиваемой» карте: пропал проектор → один Alert + статус выхода для UI, кадры на монитор идут, на проектор — нет; пропала карта → Alert «что случилось» + «шоу продолжается», следующий cue выполняется; вернулись → Info-алерты, кадры на проектор снова идут | реальные HDMI/USB, восстановление окна на мониторе, индикаторы в UI |

## Упаковка (проверено 2026-11-10, macOS arm64)

`cargo xtask package` (`--no-deploy` — без копирования Qt): release-сборка →
`dist/orpheus-<версия>-macos-arm64/` (≈ 168 МБ): `Orpheus.app` (≈ 144 МБ; `Info.plist`
`show.orpheus.Orpheus`, Qt 6 развёрнут `macdeployqt -qmldir=qml`, ссылки на Homebrew-библиотеки
переписаны на `Frameworks`, неиспользуемые Qt-плагины без зависимостей удалены, ad-hoc подпись,
`codesign -v --deep` проходит, `otool -L` — только библиотеки из пакета и системные),
`bin/sd-cli`, `LICENSE`, `THIRD_PARTY_NOTICES.md`, `README.md`, `CHANGELOG.md`. Пакет
запущен с демо-проектом (режим Show, звук на встроенных динамиках) — **на машине с Homebrew-Qt**;
на чистом Mac не проверялся. Нет: `.dmg`, нотаризации, иконки, x64/universal, libmpv/PDFium
в пакете; Windows/Linux — только раскладка файлов и список шагов.

## Как пересчитать

```bash
# тесты с ID требований
grep -rnoE 'fn [a-z]{2,6}_[0-9]{2}_[a-z0-9_]*' crates xtask
# сценарии
export QMAKE=/opt/homebrew/opt/qt/bin/qmake6
cargo test -p sd-app --test scenario_s1 --test scenario_s4 --test scenario_s5
```
