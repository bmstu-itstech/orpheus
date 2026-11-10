# Трассировка требований: ID → код → тест (QA-03)

Каждое требование P0 должно быть покрыто хотя бы одним тестом. Имена тестов начинаются с ID
требования в нижнем регистре (`ARC-17` → `arc_17_…`), поэтому таблицу можно сверить
командой:

```bash
grep -rnoE 'fn [a-z]{2,6}_[0-9]{2}_[a-z0-9_]*' crates xtask
```

Таблица обновляется при закрытии каждого этапа (вручную; автоматическая генерация — план).
Последнее обновление: **2026-11-10** (аудит P0 релиза 0.1 — `docs/release-0.1-audit.md`;
первая таблица — M0/M1, `sd-model`, `sd-core`, `xtask`). Тесты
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

## M6 — Timeline (TL-01…TL-07, TRG-01, S2)

| ID | Требование (кратко) | Crate / модуль | Тест(ы) | Статус |
|---|---|---|---|---|
| TL-01 | Дорожки audio/media/document/control/automation + маркеры; хранение | `sd-model::timeline`, `sd-model::validate`, `sd-storage::project`, `sd-engine::timeline` | `tl_01_json_shape_round_trips_and_keeps_unknown_fields`, `tl_01_commands_parse_with_kind_tags`, `tl_01_validation_detects_overlaps_missing_assets_and_bad_markers`, `tl_01_timelines_are_stored_one_per_file_and_round_trip`, `tl_01_document_and_control_events_fire_once_and_are_chased_on_seek`, `dat_03_golden_projects_round_trip_byte_identical` (`concert.sdshow`) | ✅ |
| TL-02 | Ключевые кадры linear / step / ease / bezier | `sd-model::timeline::evaluate`, `sd-engine::timeline` | `tl_02_linear_interpolation_and_holds_outside`, `tl_02_step_interpolation_holds_until_next_key`, `tl_02_ease_interpolation_is_symmetric_and_flat_at_ends`, `tl_02_bezier_interpolation_matches_css_curves`, `tl_02_interpolation_kind_belongs_to_the_segment_start`, `tl_02_automation_track_drives_bus_gain_along_the_curve` | ✅ |
| TL-03 | Маркеры hold / jump / loop / stop | `sd-core::timeline_edit`, `sd-engine::timeline` | `tl_03_marker_rules`, `tl_03_hold_marker_waits_for_go_and_nothing_starts_behind_it`, `tl_03_jump_loop_region_and_stop_markers`, `tl_03_open_loop_vamps_until_go` | ✅ |
| TL-04 | Snap, split, ripple, мультивыбор, копирование, масштаб, линейка | `sd-core::timeline_edit`, `sd-ui::timeline_view` | `tl_04_move_rejects_overlap_and_kind_mismatch_but_allows_swaps`, `tl_04_trim_moves_in_point_and_clamps_to_neighbours`, `tl_04_trim_end_respects_media_length`, `tl_04_split_keeps_media_continuous_and_envelope_shape`, `tl_04_ripple_delete_closes_gaps_on_the_same_track_only`, `tl_04_ripple_insert_shifts_clips_keys_and_markers`, `tl_04_snap_to_edges_markers_and_grid`, `tl_04_edits_are_undoable_through_the_core`, `tl_04_time_formats`, `tl_04_ruler_ticks_adapt_to_zoom`, `tl_04_hit_test_edges_bodies_markers_keys`, `tl_04_drag_move_snaps_and_produces_one_command_for_the_selection`, `tl_04_trim_marquee_marker_and_keyframe_gestures`, `tl_04_split_copy_paste_and_delete`, `tl_04_info_json_lists_tracks_and_selection` | ✅ (UI вручную — macOS) |
| TL-05 | play/pause/seek/loop от MasterClock, синхронизация | `sd-engine::timeline` | `tl_05_audio_clips_are_scheduled_ahead_on_the_master_clock`, `tl_05_pause_resume_and_seek_keep_positions`, `tl_05_media_clips_follow_the_playhead_within_one_frame`, `tl_05_loop_plays_the_whole_timeline_again`, `tl_05_global_pause_and_panic_include_timelines`, `tl_05_telemetry_publishes_the_playhead` | ✅ (на фейках; с реальными устройствами — не измерено) |
| TL-06 | Вложенный Timeline как cue | `sd-engine::timeline`, `sd-ui::timeline_view` | `tl_06_timeline_cue_runs_until_the_timeline_ends_then_auto_follows`, `tl_06_add_to_cue_list_creates_a_timeline_cue` | ✅ Cue List; Board — M8 |
| TL-07 | 100 дорожек × 1000 клипов без лагов | `sd-model::Track::range`, `sd-ui::timeline_view::draw_list`, `cpp/timelinecanvas.*` | `tl_07_visible_range_is_exact`, `tl_07_visible_range_matches_linear_scan`, `tl_07_draw_list_is_bounded_by_the_viewport_for_100x1000`, `tl_07_draw_list_build_time_for_100x1000`; замер в приложении — ADR 0008 (62–63 перерисовки/с, paint ≤ 4 мс) | ✅ macOS |
| TRG-01 (P1) | Триггер «по маркеру таймлайна» | `sd-model::cue::Trigger::TimelineMarker`, `sd-engine::timeline` | `trg_01_timeline_marker_triggers_a_cue` | ✅ |
| S2 | Концерт по таймлайну одной кнопкой | `sd-engine` | `s2_concert_timeline_runs_unattended_from_one_go` | ✅ (фейки) |

## Сценарии релиза 0.1 (S1, S4, S5) — сквозные headless-тесты

| Сценарий | Тест | Что внутри |
|---|---|---|
| S1 Собрание | `crates/sd-app/tests/scenario_s1.rs` · `s1_meeting_playlist_fade_presentation_clicker_video_background_music` | реальный проект и WAV, реальный Show Runner + аудиодвижок (офлайн), фейковые видео/документы |
| S4 Репетиция | `crates/sd-app/tests/scenario_s4.rs` · `s4_rehearsal_jump_to_the_middle_chase_and_run_from_there` | то же; Chase, прогон от cue, прыжок назад |
| S5 Отказ оборудования | `crates/sd-app/tests/scenario_s5.rs` · `s5_projector_and_sound_card_fail_and_return_the_show_goes_on` | весь `AppRuntime`, реальный видеодвижок (2 выхода), аудиодвижок на «выдёргиваемой» карте |

Ручная часть — `docs/manual-tests-0.1.md`; статус всех P0 — `docs/release-0.1-audit.md`.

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

## Автоматическая сводка (сгенерировано по именам тестов)

Требований ТЗ, упомянутых в именах тестов: **181**. P0-требований (с ID) в ТЗ: **210**, из них без теста с ID в имени: **43** (на 2026-11-10, после аудита релиза 0.1; полный статус всех 245 строк P0 — `docs/release-0.1-audit.md`).

| ID | Crate | Тесты |
|---|---|---|
| ARC-03 | sd-app, sd-cli | `arc_03_open_edit_save_reopen_headless`, `arc_03_run_headless_and_render_audio` |
| ARC-10 | sd-model | `arc_10_command_json_shape` |
| ARC-11 | sd-model | `arc_11_classification` |
| ARC-12 | sd-engine, sd-video | `arc_12_engine_calls_are_non_blocking`, `arc_12_runtime_commands_complete_within_1_ms` |
| ARC-13 | sd-core | `arc_13_snapshot_published_and_arc_14_events_emitted` |
| ARC-14 | sd-core, sd-engine, sd-ui | `arc_13_snapshot_published_and_arc_14_events_emitted`, `arc_14_state_events_reconstruct_runtime_for_late_subscribers`, `arc_14_fold_runtime_events` |
| ARC-15 | sd-core | `arc_15_errors_are_typed_and_state_unchanged` |
| ARC-17 | sd-core | `arc_17_depth_at_least_200_and_grouping`, `arc_17_undo_redo_round_trip` |
| AUD-01 | sd-audio | `aud_01_05_decode_probe_and_play_common_formats` |
| AUD-03 | sd-audio | `aud_03_mono_is_upmixed_and_multichannel_keeps_front_pair` |
| AUD-04 | sd-audio | `aud_04_output_rate_adapter_preserves_pitch_and_clock`, `aud_04_resampled_file_keeps_duration`, `aud_04_resamples_44k1_to_48k_with_expected_length_and_frequency` |
| AUD-05 | sd-audio | `aud_05_missing_file_is_a_typed_error_not_a_panic`, `aud_05_missing_file_is_a_typed_error`, `aud_01_05_decode_probe_and_play_common_formats` |
| AUD-10 | sd-app, sd-ui | `aud_10_aud_11_playlists_edit_move_between_and_undo`, `aud_10_duplicate_playlist_with_fresh_item_ids` |
| AUD-11 | sd-app | `aud_10_aud_11_playlists_edit_move_between_and_undo` |
| AUD-12 | sd-ui | `aud_12_13_playlist_rows_status_and_filter` |
| AUD-13 | sd-ui | `aud_12_13_playlist_rows_status_and_filter` |
| AUD-14 | sd-engine | `player_aud_14_queue_has_priority_and_aud_19_stop_after` |
| AUD-16 | sd-core | `aud_16_locked_playlist_rejects_edits` |
| AUD-19 | sd-engine | `player_aud_14_queue_has_priority_and_aud_19_stop_after` |
| AUD-20 | sd-engine | `aud_20_new_round_does_not_start_with_last`, `aud_20_shuffle_no_repeats_until_exhausted`, `player_aud_20_repeat_one_and_aud_22_next_playlist` |
| AUD-21 | sd-engine | `aud_21_global_stop_after_current` |
| AUD-22 | sd-engine | `player_aud_20_repeat_one_and_aud_22_next_playlist` |
| AUD-23 | sd-engine | `player_aud_23_pause_stop_with_fade_and_hard_stop` |
| AUD-30 | sd-engine | `aud_30_fade_in_hierarchy_item_over_playlist_over_global` |
| AUD-31 | sd-audio, sd-engine | `aud_31_gapless_scheduling_is_sample_exact`, `player_aud_31_crossfade_starts_before_end`, `player_aud_31_gapless_schedules_sample_accurate_start_and_aud_34_gap` |
| AUD-32 | sd-audio | `aud_32_curve_shapes`, `aud_32_curves_are_monotonic`, `aud_32_curves_hit_endpoints_exactly`, `aud_32_equal_power_crossfade_keeps_rms_constant`, `aud_32_equal_power_keeps_power_constant` |
| AUD-33 | sd-engine | `aud_33_manual_switch_modes_cut_fade_then_next_crossfade` |
| AUD-34 | sd-engine | `player_aud_31_gapless_schedules_sample_accurate_start_and_aud_34_gap` |
| AUD-37 | sd-audio | `aud_37_fades_gain_changes_seek_and_stop_are_click_free`, `aud_37_hard_stop_uses_micro_fade` |
| AUD-40 | sd-audio | `aud_40_65_bus_mute_solo_gain_and_test_signal`, `aud_40_db_conversions`, `aud_40_solo_mutes_siblings_but_not_path` |
| AUD-41 | sd-audio | `aud_41_master_limiter_keeps_peaks_below_ceiling`, `aud_41_peaks_never_exceed_ceiling_and_clamp_rarely_engages` |
| AUD-50 | sd-audio | `aud_50_peaks_are_cancellable`, `aud_50_peaks_roundtrip_and_reject_garbage` |
| AUD-52 | sd-audio, sd-ui, sd-app | `aud_52_meter_ballistics`, `aud_52_meters_are_published_to_telemetry`, `aud_52_fader_round_trip_and_monotonic`, `aud_52_mixer_gestures_persist_as_bus_update`, `aud_52_mixer_levels_persist_in_the_project_with_undo`, `aud_52_fader_unity_top_and_bottom` |
| AUD-55 | sd-audio | `aud_55_tap_take_resets` |
| AUD-62 | sd-audio | `aud_62_unplug_goes_silent_then_reconnects` |
| AUD-63 | sd-audio | `aud_63_delay_line_delays_by_exact_frames` |
| AUD-65 | sd-audio | `aud_65_pink_noise_is_bounded_and_nonzero`, `aud_65_sine_has_expected_period`, `aud_40_65_bus_mute_solo_gain_and_test_signal` |
| AUD-66 | sd-audio | `aud_66_voice_limit_event_is_emitted`, `aud_66_voice_limit_steals_oldest_with_fade` |
| BLD-02 | xtask | `bld_02_info_plist_has_bundle_keys_and_short_version`, `bld_02_only_out_of_bundle_dylib_links_are_rewritten` |
| CLK-01 | sd-model | `clk_01_sample_conversion_is_exact_for_whole_seconds`, `clk_01_samples_round_trip_within_one_sample` |
| CLK-02 | sd-audio | `clk_02_position_duration_seek_and_loops` |
| CLK-03 | sd-engine | `clk_03_gapless_start_is_scheduled_at_a_clock_time` |
| CLK-04 | sd-audio | `clk_04_output_latency_delays_the_signal_by_exact_frames` |
| CTL-01 | sd-io-control | `ctl_01_core_handle_is_a_sink` |
| CTL-02 | sd-io-control | `ctl_02_independent_start_stop` |
| CTL-03 | sd-io-control | `ctl_03_ctl_04_udp_roundtrip_on_loopback`, `ctl_03_ctl_32_config_rules` |
| CTL-04 | sd-io-control | `ctl_03_ctl_04_udp_roundtrip_on_loopback`, `ctl_04_status_counts_errors` |
| CTL-10 | sd-io-control | `ctl_10_ctl_11_appendix_c_table`, `ctl_10_datagram_to_command_with_osc_source`, `ctl_10_errors_never_panic`, `ctl_10_unknown_and_garbage_count_errors` |
| CTL-11 | sd-io-control | `ctl_10_ctl_11_appendix_c_table` |
| CTL-12 | sd-app, sd-io-control | `ctl_12_osc_send_to_local_socket`, `ctl_12_send_reaches_listener` |
| CTL-20 | sd-io-control | `ctl_20_ctl_22_feed_to_command_under_10ms`, `ctl_20_filter_by_device_and_channel`, `ctl_20_filter`, `ctl_20_learn_mode_returns_source`, `ctl_20_parse_voice_messages` …, `ctl_20_route_notes_cc_edges_pc` |
| CTL-21 | sd-app, sd-io-control | `ctl_21_midi_message_mapping`, `ctl_21_output_bytes` |
| CTL-22 | sd-io-control | `ctl_20_ctl_22_feed_to_command_under_10ms` |
| CTL-30 | sd-io-control | `ctl_30_rest_endpoints`, `ctl_30_state_tracks_runtime_events` |
| CTL-31 | sd-io-control | `ctl_31_websocket_events_and_throttled_telemetry` |
| CTL-32 | sd-io-control | `ctl_03_ctl_32_config_rules`, `ctl_32_cors_when_configured`, `ctl_32_lan_bind_without_token_is_refused`, `ctl_32_rate_limit`, `ctl_32_token_required_and_checked` |
| CTL-40 | sd-app, sd-io-control | `ctl_40_conflicts_same_context_only`, `ctl_40_context_beats_global_and_project_beats_defaults`, `ctl_40_profile_export_import_roundtrip`, `ctl_40_keys_resolve_through_default_profiles_and_save_works` |
| CTL-41 | sd-ui | `ctl_41_key_names` |
| CUE-01 | sd-engine | `cue_01_pre_wait_delays_execution` |
| CUE-02 | sd-engine | `cue_02_auto_continue_and_auto_follow_with_post_wait` |
| CUE-03 | sd-engine | `cue_03_hold_stops_semi_auto_but_not_auto` |
| CUE-04 | sd-model | `cue_04_number_between` |
| CUE-05 | sd-engine | `cue_05_upcoming_cues_are_preloaded` |
| CUE-06 | sd-engine | `cue_06_cue_07_states_and_manual_control` |
| CUE-07 | sd-engine | `cue_06_cue_07_states_and_manual_control` |
| CUE-10 | sd-engine | `cue_10_go_runs_standby_and_advances_pointer` |
| CUE-11 | sd-ui | `cue_11_rows_have_columns_state_and_depth` |
| CUE-12 | sd-core, sd-ui | `cue_12_kind_from_asset`, `cue_12_drop_asset_inserts_typed_cue_before_target` |
| CUE-13 | sd-ui | `cue_13_copy_paste_into_another_project_brings_assets`, `cue_13_duplicate_group_with_new_ids_and_number_between` |
| CUE-14 | sd-ui | `cue_14_inspector_patch` |
| CUE-15 | sd-io-control, sd-ui | `cue_15_escape_is_stop_not_panic`, `cue_15_space_go_escape_stop_never_panic` |
| DAT-01 | sd-storage | `dat_01_bom_tolerated`, `dat_01_deterministic_two_space_trailing_newline`, `dat_01_maps_are_sorted`, `dat_01_save_load_save_is_byte_identical`, `dat_01_two_space_indent_and_trailing_newline` |
| DAT-02 | sd-storage | `dat_02_atomic_write_failure_keeps_old_content`, `dat_02_atomic_write_replaces_and_leaves_no_temp_files`, `dat_02_backups_rotate_and_keep_five` |
| DAT-03 | sd-storage | `dat_03_current_version_is_identity`, `dat_03_golden_projects_round_trip_byte_identical`, `dat_03_missing_step_is_an_error_with_hint`, `dat_03_old_project_is_migrated_on_load`, `dat_03_runs_steps_and_stamps_version` …, `dat_03_step_error_propagates` |
| DAT-04 | sd-core, sd-model, sd-storage | `dat_04_newer_schema_opens_read_only_and_refuses_save`, `dat_04_read_only_blocks_edits`, `dat_04_unknown_fields_are_preserved`, `dat_04_unknown_fields_round_trip_everywhere` |
| DAT-05 | sd-storage | `dat_05_external_and_backslashes`, `dat_05_media_ref_for_fills_size_and_mtime`, `dat_05_media_root_form`, `dat_05_media_root_resolves_to_first_existing_root`, `dat_05_project_relative_with_forward_slashes` |
| DAT-06 | sd-cli, sd-storage | `dat_06_hash_disambiguates_same_name_and_size`, `dat_06_media_roots_are_searched_and_stored_as_media_form`, `dat_06_search_order`, `dat_06_sha256_streaming_matches_known_vector`, `dat_08_dat_06_collect_then_relink_from_the_command_line` |
| DAT-07 | sd-storage | `dat_07_autosave_every_interval_only_when_dirty_and_changed`, `dat_07_journal_lines_are_commands`, `dat_07_recover_from_autosave_when_journal_is_missing`, `dat_07_save_truncates_journal_and_stale_journal_is_ignored` |
| DAT-08 | sd-cli, sd-storage | `dat_08_collect_copies_media_and_plugins_with_relative_paths`, `dat_08_dat_06_collect_then_relink_from_the_command_line` |
| DAT-09 | sd-storage | `dat_09_key_depends_on_content_and_handler_version`, `dat_09_lru_eviction_keeps_recently_used`, `dat_09_put_get_clear` |
| DAT-10 | sd-storage | `dat_10_2_layout_matches_spec`, `dat_10_broken_file_reports_error_with_hint_and_defaults`, `dat_10_default_path_is_settings_toml`, `dat_10_missing_file_gives_defaults`, `dat_10_round_trip_partial_and_unknown_keys`, `dat_10_recent_projects_and_first_run_flag` |
| DAT-11 | sd-storage | `dat_11_force_breaks_stale_lock`, `dat_11_second_lock_fails_with_owner_and_drop_releases`, `dat_11_stale_lock_of_dead_process_is_taken_over` |
| DOC-01 | sd-docs | `doc_01_falls_back_to_poppler_when_pdfium_is_missing`, `doc_01_no_renderer_is_a_typed_error_naming_both`, `doc_01_active_renderer_is_reported`, `doc_01_no_pdf_renderer_hint_lists_poppler_install_per_os`, `doc_01_poppler_version_parsing`, `doc_01_poppler_override_is_the_only_candidate_and_missing_is_typed`, `doc_01_poppler_located_in_folder_with_both_tools`, `doc_04_real_pptx_to_pdf_to_poppler_pipeline` |
| DOC-02 | sd-docs | `doc_02_override_is_the_only_candidate_and_missing_is_typed`, `doc_02_version_parsing` |
| DOC-03 | sd-docs | `doc_03_libreoffice_not_found_hint_mentions_install_and_pdf_alternative`, `doc_03_missing_libreoffice_fails_with_hint` |
| DOC-04 | sd-docs | `doc_04_05_07_21_pptx_converts_with_progress_notes_warning_and_cache`, `doc_04_close_cancels_running_conversion`, `doc_04_conversion_args`, `doc_04_conversions_run_one_at_a_time`, `doc_04_profile_file_urls_per_os` …, `doc_04_profile_is_seeded_with_macros_disabled`, `doc_04_real_libreoffice_conversion_can_be_cancelled`, `doc_04_real_libreoffice_converts_generated_pptx`, `doc_04_real_libreoffice_pipeline_with_fake_rasterizer`, `doc_04_real_pptx_to_pdf_to_poppler_pipeline` |
| DOC-05 | sd-docs | `doc_05_cached_conversion_used_when_libreoffice_disappears`, `doc_05_corrupt_cache_entry_is_a_miss`, `doc_05_store_and_lookup_by_sha_and_versions`, `doc_04_05_07_21_pptx_converts_with_progress_notes_warning_and_cache` |
| DOC-07 | sd-docs | `doc_04_05_07_21_pptx_converts_with_progress_notes_warning_and_cache` |
| DOC-09 | sd-docs | `doc_09_page_count_change_keeps_page_clamped` |
| DOC-10 | sd-docs | `doc_10_cache_hit_does_not_render_again`, `doc_10_explicit_prefetch_hint`, `doc_10_fit_preserves_aspect_and_stays_inside`, `doc_10_large_document_opens_without_rendering_pages`, `doc_10_lru_evicts_least_recently_used_within_budget` …, `doc_10_real_pdfium_renders_mixed_page_sizes`, `doc_10_render_prefetches_three_pages_each_side_in_background`, `doc_10_real_poppler_renders_mixed_page_sizes_and_rotation`, `doc_10_real_poppler_1080p_render_time`, `doc_10_real_renderer_prefetch_makes_next_slide_instant`, `doc_10_pdfinfo_parsing_sizes_and_rotation`, `doc_10_pdfinfo_parsing_tolerates_decimal_comma_and_reports_gaps`, `doc_10_render_args_target_exact_size_and_swap_for_rotated_pages`, `doc_10_rgb_to_rgba_exact_and_resized` |
| DOC-11 | sd-docs | `doc_11_landscape_and_portrait_pages_fit_the_same_box`, `doc_11_pdf_opens_via_poll_and_renders_mixed_sizes_fitted` |
| DOC-12 | sd-docs, sd-engine | `doc_12_14_document_navigation_and_end_behaviour`, `doc_12_black_white_toggles_are_exclusive_and_navigation_unblanks`, `doc_12_next_prev_first_last_goto` |
| DOC-13 | sd-engine | `doc_13_slide_transitions_cut_by_default_dissolve_clamped` |
| DOC-14 | sd-docs, sd-engine | `doc_14_end_of_document_behaviours`, `doc_12_14_document_navigation_and_end_behaviour` |
| DOC-16 | sd-docs | `doc_16_state_round_trips_through_json_and_is_clamped_on_restore` |
| DOC-17 | sd-docs | `doc_17_documents_are_independent` |
| DOC-21 | sd-docs | `doc_21_hidden_slides_are_skipped_in_visible_notes`, `doc_21_notes_follow_presentation_order_via_relationships`, `doc_04_05_07_21_pptx_converts_with_progress_notes_warning_and_cache` |
| DOC-22 | sd-docs | `doc_22_load_notes_md_from_disk`, `doc_22_notes_md_headings_map_to_pages`, `doc_22_pdf_notes_from_sidecar_markdown` |
| DOC-23 | sd-ui | `doc_23_page_keys_parse_and_render_async` |
| DOC-30 | sd-io-control, sd-ui | `doc_30_clicker_pages_in_presenter_context`, `doc_30_presentation_profile`, `doc_30_presentation_keys_in_main_and_presenter` |
| DOC-31 | sd-engine, sd-ui | `doc_31_document_under_control_follows_last_document_cue`, `doc_31_layer_doc_page_becomes_the_document_under_control` |
| DOC-32 | sd-docs, sd-engine, sd-io-control | `doc_32_clicker_debounce`, `doc_32_debounce_ignores_repeats_within_window`, `doc_32_debounce_window` |
| DOC-34 | sd-io-control | `doc_34_document_actions_over_http_osc_and_midi` |
| DOC-41 | sd-docs | `doc_41_corrupt_missing_oversized_and_unsupported_files_are_typed_errors`, `doc_41_page_count_limit`, `doc_41_real_pdfium_rejects_corrupt_file`, `doc_41_real_poppler_rejects_corrupt_and_missing_files`, `doc_41_hung_tool_is_killed_at_the_deadline`, `doc_41_ppm_parsing_accepts_valid_and_rejects_malformed`, `doc_41_render_box_is_clamped`, `doc_41_render_timeout_returns_instead_of_hanging` …, `doc_41_renderer_panic_is_contained` |
| NFR-01 | sd-audio | `nfr_01_go_to_first_sample_of_preloaded_voice_within_30ms` |
| NFR-02 | sd-audio | `nfr_02_buffer_is_clamped_to_64_2048`, `nfr_02_proxy_32_stereo_voices_with_fades_render_faster_than_real_time` |
| NFR-03 | sd-video | `vid_30_nfr_03_prepared_video_is_on_screen_in_the_first_frame_after_show`, `vid_30_nfr_03_show_after_prepare_is_visible_on_the_next_frame` |
| NFR-04 | sd-video | `nfr_04_decodes_every_frame_in_order_without_drops` |
| NFR-05 | sd-app | `nfr_05_hung_ui_does_not_stop_the_show` |
| NFR-06 | sd-app, sd-storage | `nfr_06_crash_without_save_is_fully_recovered_from_journal`, `nfr_06_torn_last_line_is_ignored`, `nfr_06_unsaved_edits_recovered_after_crash` |
| NFR-07 | sd-storage | `nfr_07_open_500_cue_project_fast` |
| NFR-11 | sd-ui | `nfr_11_language_choice` |
| NFR-13 | xtask | `nfr_13_backends_must_not_depend_on_each_other`, `nfr_13_clean_workspace_passes`, `nfr_13_composition_roots_may_depend_on_everything`, `nfr_13_duplicate_kinds_reported_once`, `nfr_13_engine_and_ui_and_storage_are_restricted` …, `nfr_13_external_deps_are_ignored_and_unknown_crates_flagged`, `nfr_13_model_must_not_depend_on_internal_crates` |
| NFR-14 | sd-core | `nfr_14_job_reports_progress_and_can_be_cancelled` |
| OBS-01 | sd-app | `obs_01_old_daily_logs_are_pruned` |
| OBS-03 | sd-app | `obs_03_crash_report_has_versions_project_thread_and_stack` |
| PLG-01 | sd-plugin-api, sd-plugin-host | `plg_01_needs_approval_until_granted`, `plg_01_restrict_to_granted` |
| PLG-02 | sd-plugin-host | `plg_02_bytecode_is_rejected`, `plg_02_memory_bomb_is_stopped`, `plg_02_sandbox_escapes_are_blocked` |
| PLG-10 | sd-plugin-host | `plg_10_extracts_and_reuses`, `plg_10_project_local_wins_and_version_req` |
| PLG-11 | sd-plugin-host | `plg_11_crash_after_init_fails_running_cue_and_removes_contributions`, `plg_11_crash_restarts_three_times_then_failed`, `plg_11_hang_is_detected_and_killed` |
| PLG-12 | sd-plugin-host | `plg_12_safe_mode_and_plg_13_missing_and_disabled` |
| PLG-13 | sd-plugin-host | `plg_12_safe_mode_and_plg_13_missing_and_disabled` |
| PLG-15 | sd-storage | `plg_15_plugin_settings_round_trip_and_removed_on_delete` |
| PLG-20 | sd-plugin-api, sd-plugin-host | `plg_20_api_compat`, `plg_20_incompatible_api_version` |
| PLG-21 | sd-plugin-api, sd-plugin-host | `plg_21_burst_then_refill`, `plg_21_garbage_output_is_an_error_not_a_crash`, `plg_21_rejects_malformed`, `plg_21_too_large_is_skipped_and_reader_recovers` |
| PLG-22 | sd-plugin-api | `plg_22_all_components_parse_and_validate` |
| PLG-23 | sd-app, sd-engine, sd-plugin-host | `plg_23_cue_start_finishes_and_stop_is_routed`, `plg_23_plugin_cue_runs_and_finishes_auto_follow_continues`, `plg_23_project_local_lua_plugin_cue_runs`, `plg_23_running_cue_finishes_via_timer_and_stop_is_routed` |
| PRE-01 | sd-engine | `pre_01_04_10_checklist`, `pre_01_pre_02_pre_04_pre_10_checklist` |
| PRE-02 | sd-engine | `pre_01_pre_02_pre_04_pre_10_checklist` |
| PRE-03 | sd-engine | `pre_03_matches_displays_like_output_windows`, `pre_03_display_missing_or_wrong_resolution_and_pre_05_plugins` |
| PRE-04 | sd-engine | `pre_01_pre_02_pre_04_pre_10_checklist` |
| PRE-05 | sd-engine | `pre_03_display_missing_or_wrong_resolution_and_pre_05_plugins` |
| PRE-10 | sd-engine | `pre_01_pre_02_pre_04_pre_10_checklist` |
| RT-01 | sd-audio | `rt_01_callback_does_not_allocate_with_many_voices_and_fades` |
| RT-02 | sd-audio | `rt_02_ramp_reaches_target_exactly_and_is_smooth` |
| RT-05 | sd-audio | `rt_05_panic_in_callback_mutes_alerts_and_recovers` |
| RT-06 | sd-engine | `rt_06_scheduler_start_jitter_with_real_time_ticks` |
| RUN-01 | sd-engine | `run_01_manual_mode_ignores_auto_continue` |
| RUN-02 | sd-engine | `run_02_semi_auto_runs_auto_follow_chain` |
| RUN-04 | sd-engine | `run_04_global_pause_keeps_relative_timing`, `run_05_stop_all_clears_and_run_04_pause_all_pauses_operator_layers` |
| RUN-05 | sd-engine | `run_05_panic_soft_fades_and_blacks_out_hard_is_immediate`, `run_05_stop_all_clears_and_run_04_pause_all_pauses_operator_layers` |
| RUN-06 | sd-engine | `run_06_chase_restores_layers_pages_and_players`, `run_06_jump_back_clears_layers_that_are_filled_later` |
| RUN-08 | sd-engine | `run_08_show_log_records_source` |
| SAFE-01 | sd-core | `safe_01_edits_blocked_in_show_runtime_allowed_list_works` |
| SAFE-02 | sd-ui | `safe_02_double_click_fires`, `safe_02_hold_fires_once_at_threshold`, `safe_02_release_exactly_at_threshold_fires`, `safe_02_short_click_never_fires` |
| SAFE-03 | sd-ui | `safe_03_cpu_share_of_all_cores` (CPU в строке состояния; GPU — нет) |
| SEC-01 | sd-docs | `sec_01_child_is_killed_on_timeout_and_cancel`, `sec_01_garbage_and_missing_parts_are_typed_errors` |
| TL-01 | sd-engine, sd-model, sd-storage | `tl_01_document_and_control_events_fire_once_and_are_chased_on_seek`, `tl_01_commands_parse_with_kind_tags`, `tl_01_json_shape_round_trips_and_keeps_unknown_fields`, `tl_01_validation_detects_overlaps_missing_assets_and_bad_markers`, `tl_01_timelines_are_stored_one_per_file_and_round_trip` |
| TL-02 | sd-engine, sd-model | `tl_02_automation_track_drives_bus_gain_along_the_curve`, `tl_02_bezier_interpolation_matches_css_curves`, `tl_02_ease_interpolation_is_symmetric_and_flat_at_ends`, `tl_02_interpolation_kind_belongs_to_the_segment_start`, `tl_02_linear_interpolation_and_holds_outside` … |
| TL-03 | sd-core, sd-engine | `tl_03_marker_rules`, `tl_03_hold_marker_waits_for_go_and_nothing_starts_behind_it`, `tl_03_jump_loop_region_and_stop_markers`, `tl_03_open_loop_vamps_until_go` |
| TL-04 | sd-core, sd-ui | `tl_04_edits_are_undoable_through_the_core`, `tl_04_move_rejects_overlap_and_kind_mismatch_but_allows_swaps`, `tl_04_ripple_delete_closes_gaps_on_the_same_track_only`, `tl_04_ripple_insert_shifts_clips_keys_and_markers`, `tl_04_snap_to_edges_markers_and_grid` … |
| TL-05 | sd-engine | `tl_05_audio_clips_are_scheduled_ahead_on_the_master_clock`, `tl_05_global_pause_and_panic_include_timelines`, `tl_05_loop_plays_the_whole_timeline_again`, `tl_05_media_clips_follow_the_playhead_within_one_frame`, `tl_05_pause_resume_and_seek_keep_positions` … |
| TL-06 | sd-engine, sd-ui | `tl_06_timeline_cue_runs_until_the_timeline_ends_then_auto_follows`, `tl_06_add_to_cue_list_creates_a_timeline_cue` |
| TL-07 | sd-model, sd-ui | `tl_07_visible_range_is_exact`, `tl_07_visible_range_matches_linear_scan`, `tl_07_draw_list_build_time_for_100x1000`, `tl_07_draw_list_is_bounded_by_the_viewport_for_100x1000` |
| TRG-01 | sd-engine, sd-io-control | `trg_01_crossing_rules`, `trg_01_show_start_trigger_fires_once_on_first_go`, `trg_01_time_of_day_parsing`, `trg_01_time_of_day_trigger_fires_when_the_clock_passes`, `trg_01_timeline_marker_triggers_a_cue` … |
| TRG-02 | sd-engine | `trg_01_trg_02_cue_finished_trigger_starts_another_cue` |
| TRG-04 | sd-io-control | `trg_04_learn_slot_one_shot` |
| UI-01 | sd-ui | `ui_01_only_changed_models_are_delivered`, `ui_01_tokens_parse_and_override` |
| UI-07 | sd-ui | `nfr_11_language_choice`, `ui_07_message_catalogue_is_well_formed` (смена языка без перезапуска — ручная проверка) |
| UI-10 | sd-ui | `ui_10_app_shortcuts` |
| UI-11 | sd-app, sd-ui | `ui_11_import_probes_audio_and_rejects_unknown_files`, `ui_11_file_urls_are_decoded` |
| UI-12 | sd-ui | `ui_12_core_messages_are_translated` |
| UI-13 | sd-app | `ui_13_new_project_and_demo_and_check`, `ui_13_projects_from_the_shell_open_in_the_runtime` (экраны мастера — скриншоты) |
| UI-16 | sd-ui | `ui_16_alerts_counted_and_critical_kept` |
| VID-01 | sd-ui | `vid_01_add_and_edit_screen` |
| VID-02 | sd-ui | `vid_02_vid_04_outputs_add_map_disable_remove` (окна выходов на реальных мониторах — ручная проверка), `vid_02_latest_frame_wins_and_no_copy` |
| VID-03 | sd-video | `vid_03_04_one_screen_to_many_outputs_skips_missing`, `vid_03_missing_output_stops_receiving_frames_and_reports` |
| VID-04 | sd-video, sd-ui | `vid_02_vid_04_outputs_add_map_disable_remove`, `vid_04_fill_mapping_is_clipped_to_destination`, `vid_04_frames_reach_all_mapped_outputs_and_previews`, `vid_04_output_fit_letterboxes_with_black`, `vid_04_split_screen_across_two_outputs`, `vid_03_04_one_screen_to_many_outputs_skips_missing` |
| VID-05 | sd-video | `vid_05_blackout_fades_and_recovers`, `vid_05_blackout_fill`, `vid_05_freeze_holds_the_last_frame`, `vid_05_test_pattern_overrides_content`, `vid_05_test_pattern_renders_bars_grid_and_text` |
| VID-06 | sd-video, sd-engine, sd-ui | `vid_06_downscale_averages`, `vid_06_layer_telemetry_publishes_and_clears`, `vid_06_preview_stats` |
| VID-10 | sd-video, sd-model, sd-engine, sd-ui | `vid_10_reordering_layers_moves_their_content`, `vid_10_layer_moves_follow_ids`, `vid_10_reorder_and_remove_layers_keep_slot_records_on_their_layer`, `vid_10_layer_add_set_move_remove`, `vid_10_fit_letterbox_pixels`, `vid_10_fit_modes`, `vid_10_layer_transform_default_is_centred_fit`, `vid_10_layer_transform_scale_rotate_anchor_position`, `vid_10_plan_fit_modes_place_content` …, `vid_10_z_order_is_layer_index_and_opacity_multiplies` |
| VID-11 | sd-model, sd-engine, sd-ui | `vid_11_layer_runtime_commands_parse`, `vid_11_layer_play_uses_the_media_cue_path_and_reports_media`, `vid_11_operator_takes_a_layer_from_a_cue_and_a_cue_takes_it_back`, `vid_11_cue_from_layer_targets_the_layer_by_id` |
| VID-12 | sd-video, sd-engine | `vid_12_loop_toggle_reopens_at_the_current_position`, `vid_12_loop_modes`, `vid_12_loop_n_times_finishes_after_last_iteration`, `vid_12_loops_restart_at_the_in_point` |
| VID-13 | sd-video, sd-engine | `vid_13_finished_video_is_reported_on_its_layer`, `vid_13_content_finished_and_clear_on_end`, `vid_13_on_end_clear_removes_content`, `vid_13_on_end_fade_out_ends_at_black`, `vid_13_on_end_hold_keeps_last_frame_and_reports_once` |
| VID-14 | sd-video, sd-engine | `vid_14_seek_moves_position_and_rearms_end`, `vid_14_layer_transport_pause_resume_seek_clear`, `vid_14_frame_timing_and_in_point`, `vid_14_in_out_points`, `vid_40_bus_volume_mute_and_silent_files` (громкость/mute звука) |
| VID-15 | sd-video | `vid_15_blend_modes` |
| VID-22 | sd-video | `vid_22_gif_animation_frames_follow_the_clock`, `vid_22_still_formats_decode` |
| VID-24 | sd-video | `vid_24_broken_and_missing_files_fail_with_typed_errors`, `vid_24_errors_have_hints_and_map_to_engine_errors`, `vid_24_parses_video_with_audio`, `vid_24_probe_reports_stream_facts_and_friendly_errors`, `vid_24_rejects_files_without_streams` |
| VID-30 | sd-video | `vid_30_nfr_03_prepared_video_is_on_screen_in_the_first_frame_after_show`, `vid_30_nfr_03_show_after_prepare_is_visible_on_the_next_frame` |
| VID-31 | sd-video | `vid_31_dissolve_items_form_a_group_whose_opacities_sum_to_layer_opacity`, `vid_31_dissolve_progression_on_screen`, `vid_31_dissolve_starts_when_incoming_is_ready_and_weights_sum_to_one`, `vid_31_group_crossfade_has_no_background_dip` |
| VID-32 | sd-video | `vid_32_skipped_frames_are_counted_as_dropped` |
| VID-34 | sd-video | `vid_34_lru_budget_evicts_least_recently_used` |
| VID-40 | sd-audio, sd-video, sd-engine, sd-app | `vid_40_sound_starts_on_the_bus_at_the_pictures_planned_time`, `vid_40_armed_video_preloads_its_sound_and_starts_with_a_short_lead`, `vid_40_bus_volume_mute_and_silent_files`, `vid_40_layer_transport_moves_sound_with_picture`, `vid_40_global_pause_stop_panic_and_end_of_picture`, `vid_40_cue_stop_fade_cue_and_document_takeover`, `vid_40_video_sound_is_heard_where_the_picture_is`, `vid_40_unplayable_or_missing_sound_keeps_the_picture`, `vid_40_video_containers_audio_track_decodes_in_sync`, `vid_40_clock_locked_voice_skips_late_part_to_stay_on_the_clock`, `vid_40_show_at_anchors_playback_to_the_planned_start`, `vid_40_show_at_real_decoder_keeps_the_planned_timeline`, `vid_40_demo_video_has_a_sound_track`, `s1_meeting_playlist_fade_presentation_clicker_video_background_music` |

### P0 без теста с ID в имени

Процессные (CI, GitHub, документы), архитектурные, UI и ручные проверки на 3 ОС — статус и причина по каждому в `docs/release-0.1-audit.md`:

NFR-09, NFR-10, ARC-01, ARC-02, RT-03, RT-04, GL-01, REP-01, REP-02, REP-03, AUD-06, AUD-60, AUD-61, VID-09, VID-20, VID-33, DOC-01, DOC-20, DOC-24, DOC-40, PLG-03, PLG-30, UI-02, UI-03, UI-04, UI-06, UI-15, BLD-01, BLD-03, BLD-04, BLD-10, BLD-11, QA-01, QA-02, QA-03, OBS-02, SEC-02, SEC-03, SEC-04, DOCS-01, DOCS-02, DOCS-05
