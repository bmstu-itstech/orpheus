//! Translation of messages that reach the UI as plain text from the core, the engines and
//! `sd-app` (command errors, alerts, pre-show checklist, service errors) — UI-07 / UI-12.
//! See ADR 0007.
//!
//! Those crates keep producing English text (logs, HTTP/OSC replies and plugins stay
//! English and stable). The UI translates at the last moment, like `qsTr` does for QML: the
//! **English text is the key**. Messages with variable parts are matched against templates:
//!
//! * `{}` — a verbatim part (file name, cue number, id…);
//! * `{t}` — a part that is itself translated (a noun such as `cue`, or a nested message,
//!   e.g. `cue 3 «Intro»: media file «a.wav» is missing`);
//! * in the translation, `{0}`, `{1}`… refer to the parts in order (word order may change).
//!
//! Unknown messages are shown unchanged (English is better than nothing). Adding a message:
//! add the English template and its translation to [`RU`]; the test below checks that every
//! entry is well-formed.

/// English template → Russian. Exact strings (no placeholders) are looked up first.
static RU: &[(&str, &str)] = &[
    // ── sd-model: CommandError constructors ──
    ("{t} `{}` not found", "Не найдено: {0} «{1}»"),
    (
        "Check the name or id; the object may have been removed.",
        "Проверьте имя или идентификатор: объект мог быть удалён.",
    ),
    (
        "Fix the command arguments and retry.",
        "Исправьте параметры команды и повторите.",
    ),
    ("{t} `{}` already exists", "Уже существует: {0} «{1}»"),
    (
        "Use a different id or remove the existing object.",
        "Используйте другой идентификатор или удалите существующий объект.",
    ),
    (
        "`{}` changes the project and is blocked in Show mode",
        "«{0}» изменяет проект и заблокировано в режиме Show",
    ),
    (
        "Switch to Edit mode to change the project.",
        "Переключитесь в режим Edit, чтобы изменить проект.",
    ),
    ("{t} is locked", "Заблокировано: {0}"),
    (
        "Unlock it in the inspector before editing.",
        "Снимите блокировку в инспекторе перед изменением.",
    ),
    (
        "The subsystem is not running; check Diagnostics.",
        "Подсистема не запущена — проверьте диагностику.",
    ),
    // ── nouns used in the messages above ──
    ("player", "плеер"),
    ("playlist", "плейлист"),
    ("playlist «{}»", "плейлист «{0}»"),
    ("playlist item", "элемент плейлиста"),
    ("sequence", "список cue"),
    ("cue list", "Cue List"),
    ("cue", "cue"),
    ("bus", "шина"),
    ("screen", "экран"),
    ("layer", "слой"),
    ("asset", "файл библиотеки"),
    ("document", "документ"),
    ("output", "выход"),
    ("mapping", "назначение"),
    ("plugin", "плагин"),
    // ── sd-core ──
    (
        "internal error while executing `{}`",
        "Внутренняя ошибка при выполнении «{0}»",
    ),
    (
        "The show continues. Save the project and restart when convenient; a crash report was written.",
        "Шоу продолжается. Сохраните проект и перезапустите программу, когда будет удобно; отчёт о сбое записан.",
    ),
    ("internal error", "Внутренняя ошибка"),
    ("See the crash report.", "См. отчёт о сбое."),
    ("nothing to undo", "Нечего отменять"),
    ("nothing to redo", "Нечего повторять"),
    (
        "playback engine is not running",
        "Движок воспроизведения не запущен",
    ),
    (
        "the project is open read-only",
        "Проект открыт только для чтения",
    ),
    (
        "It was saved by a newer Orpheus version. Use “Save as copy” to edit.",
        "Он сохранён более новой версией Orpheus. Чтобы изменять, используйте «Сохранить копию».",
    ),
    ("core is shut down", "Ядро остановлено"),
    (
        "project name must not be empty",
        "Название проекта не может быть пустым",
    ),
    (
        "only one Master bus is allowed; set `parent`",
        "Шина Master может быть только одна; укажите `parent`",
    ),
    (
        "the Master bus cannot be removed",
        "Шину Master нельзя удалить",
    ),
    (
        "screen resolution must be positive",
        "Разрешение экрана должно быть больше нуля",
    ),
    ("cue `{}` already exists", "Cue «{0}» уже существует"),
    (
        "a cue cannot be moved into itself",
        "Cue нельзя переместить внутрь самого себя",
    ),
    (
        "`{}` is not an edit command",
        "«{0}» — не команда редактирования",
    ),
    // ── sd-engine ──
    ("media file «{}» is missing", "Медиафайл «{0}» не найден"),
    (
        "media file for «{}» is missing",
        "Медиафайл для «{0}» не найден",
    ),
    (
        "Open Relink media to locate it, or replace the file.",
        "Откройте «Перепривязать медиа», чтобы найти файл, или замените его.",
    ),
    (
        "Use Relink media to locate the file.",
        "Найдите файл через «Перепривязать медиа».",
    ),
    (
        "cue kind `{}` is not available (plugin missing?)",
        "Тип cue «{0}» недоступен (нет плагина?)",
    ),
    (
        "Install/enable the plugin; the cue is kept and skipped.",
        "Установите или включите плагин; cue сохранён и будет пропущен.",
    ),
    (
        "Install/enable the plugin; the cue was skipped.",
        "Установите или включите плагин; cue пропущен.",
    ),
    (
        "Install / enable / approve the plugin; the cue was skipped.",
        "Установите, включите или одобрите плагин; cue пропущен.",
    ),
    ("cue {} «{}»: {t}", "Cue {0} «{1}»: {2}"),
    ("plugins are disabled", "Плагины отключены"),
    ("`{}` is required", "Нужен параметр `{0}`"),
    (
        "asset is not a PDF/PPTX document",
        "Файл не является документом PDF/PPTX",
    ),
    ("no document on this layer", "На этом слое нет документа"),
    (
        "no document is open on this layer",
        "На этом слое не открыт документ",
    ),
    (
        "Run a document cue first.",
        "Сначала запустите cue документа.",
    ),
    (
        "Check the control target and network settings.",
        "Проверьте адрес получателя и настройки сети.",
    ),
    (
        "a transport cue cannot target itself",
        "Cue транспорта не может ссылаться на себя",
    ),
    (
        "no document is under control",
        "Нет документа под управлением",
    ),
    (
        "Start a document cue or pick the controlled document.",
        "Запустите cue документа или выберите управляемый документ.",
    ),
    (
        "action `{}` is not registered",
        "Действие «{0}» не зарегистрировано",
    ),
    (
        "Enable the plugin that provides it.",
        "Включите плагин, который его предоставляет.",
    ),
    (
        "`{}` is not a runtime command",
        "«{0}» — не команда выполнения",
    ),
    (
        "Check audio devices in Settings.",
        "Проверьте аудиоустройства в настройках.",
    ),
    (
        "Check displays in Settings.",
        "Проверьте мониторы в настройках.",
    ),
    ("nothing is on standby", "Нет cue в ожидании"),
    (
        "Select the cue to run next, or the end of the list was reached.",
        "Выберите следующий cue — или достигнут конец списка.",
    ),
    (
        "The show continues on the remaining outputs.",
        "Шоу продолжается на остальных выходах.",
    ),
    ("audio dropouts: {}", "Пропуски звука: {0}"),
    (
        "Increase the buffer size in Settings.",
        "Увеличьте размер буфера в настройках.",
    ),
    (
        "voice limit reached; oldest voice faded out",
        "Достигнут предел одновременных звуков; самый старый плавно остановлен",
    ),
    ("cannot preload {}: {}", "Не удалось подготовить {0}: {1}"),
    ("Check the file.", "Проверьте файл."),
    ("Check the media file.", "Проверьте медиафайл."),
    (
        "plugin cue failed: {}",
        "Cue плагина завершился с ошибкой: {0}",
    ),
    (
        "See the plugin log in the Plugins window.",
        "См. журнал плагина в окне «Плагины».",
    ),
    ("the playlist is empty", "Плейлист пуст"),
    ("nothing is playing", "Ничего не играет"),
    ("no active playlist", "Нет активного плейлиста"),
    ("queue index out of range", "Номер в очереди вне диапазона"),
    // ── engines (sd-audio / sd-video / sd-docs hints) ──
    (
        "audio render panicked: output was muted and the mixer reset (RT-05)",
        "Сбой обработки звука: выход заглушён, микшер перезапущен (RT-05)",
    ),
    (
        "Relink the media file (Library → Find missing).",
        "Перепривяжите медиафайл (Библиотека → Найти недостающие).",
    ),
    (
        "Check file permissions and that the drive is connected.",
        "Проверьте права доступа к файлу и что диск подключён.",
    ),
    (
        "The file may be damaged; try re-exporting it.",
        "Возможно, файл повреждён; попробуйте экспортировать его заново.",
    ),
    ("Restart the application.", "Перезапустите программу."),
    // ── sd-engine: pre-show checklist (§14.8) ──
    ("All media files found", "Все медиафайлы найдены"),
    ("{} files", "Файлов: {0}"),
    ("Missing media files", "Не найдены медиафайлы"),
    (
        "Cues of unknown kind (plugin missing)",
        "Cue неизвестного типа (нет плагина)",
    ),
    ("Audio device ready", "Аудиоустройство готово"),
    ("Unusual audio settings", "Необычные настройки звука"),
    ("Audio device unavailable", "Аудиоустройство недоступно"),
    ("Resolution differs", "Разрешение не совпадает"),
    (
        "{}: screen {}×{}, display {}×{}",
        "{0}: экран {1}×{2}, монитор {3}×{4}",
    ),
    ("Display output present", "Видеовыход на месте"),
    (
        "{} (window, development mode)",
        "{0} (окно, режим разработки)",
    ),
    ("Display output missing", "Видеовыход не подключён"),
    ("LibreOffice not found", "LibreOffice не найден"),
    ("Needed to convert PPTX", "Нужен для конвертации PPTX"),
    ("Presentations converted", "Презентации сконвертированы"),
    (
        "Presentations not converted yet",
        "Презентации ещё не сконвертированы",
    ),
    ("PDF renderer ready", "Рендерер PDF готов"),
    ("PDF renderer not available", "Рендерер PDF недоступен"),
    ("Plugin loaded", "Плагин загружен"),
    ("Plugin failed", "Сбой плагина"),
    ("Plugin missing", "Плагин не найден"),
    // ── sd-ui / sd-app ──
    ("invalid command: {}", "Неверная команда: {0}"),
    (
        "Check free disk space and write permissions of the project folder.",
        "Проверьте свободное место на диске и права на запись в папку проекта.",
    ),
    ("cue {} not found", "Cue {0} не найден"),
    ("bus {} not found", "Шина {0} не найдена"),
    ("asset {} not found", "Файл библиотеки {0} не найден"),
    // ── Screens workspace (screen_actions.rs, sd-engine layers.rs) ──
    ("screen {} not found", "Экран {0} не найден"),
    ("layer {} not found", "Слой {0} не найден"),
    ("output {} not found", "Выход {0} не найден"),
    ("`{}` must be a number", "«{0}» должно быть числом"),
    ("the name must not be empty", "Имя не может быть пустым"),
    (
        "resolution must be 1…{} pixels",
        "Разрешение должно быть от 1 до {0} пикселей",
    ),
    (
        "`{}` is not a colour (#rrggbb)",
        "«{0}» — не цвет (#rrggbb)",
    ),
    ("unknown blend mode {}", "Неизвестный режим наложения {0}"),
    ("unknown fit mode {}", "Неизвестный режим подгонки {0}"),
    (
        "unknown screen action `{}`",
        "Неизвестное действие с экраном «{0}»",
    ),
    (
        "«{}» is not a video or an image",
        "«{0}» — не видео и не изображение",
    ),
    (
        "nothing is playing on this layer",
        "На этом слое ничего не воспроизводится",
    ),
    ("only videos can loop", "Зациклить можно только видео"),
    ("the project has no Cue List", "В проекте нет Cue List"),
    // ── Cue Lists (cue_lists.rs) ──
    ("cue list {} not found", "Cue List {0} не найден"),
    (
        "the last Cue List cannot be deleted",
        "Последний Cue List удалить нельзя",
    ),
    (
        "unknown cue list operation `{}`",
        "Неизвестное действие со списком cue «{0}»",
    ),
    ("`{}` is not a number", "«{0}» — не число"),
    ("invalid JSON: {}", "Неверный JSON: {0}"),
    ("the project is closed", "Проект закрыт"),
    (
        "no settings folder on this system",
        "В системе нет папки настроек",
    ),
    (
        "{}: unsupported file type — use audio, video, images, PDF or PPTX",
        "{0}: неподдерживаемый тип файла — используйте звук, видео, изображения, PDF или PPTX",
    ),
    (
        "unsaved changes from a previous session were found",
        "Найдены несохранённые изменения с прошлого сеанса",
    ),
    (
        "audio device unavailable ({}); running silent",
        "Аудиоустройство недоступно ({0}); работаем без звука",
    ),
    ("import is not available", "Импорт недоступен"),
    ("saving is not available", "Сохранение недоступно"),
    ("settings are not available", "Настройки недоступны"),
    ("nothing to recover", "Нечего восстанавливать"),
    ("{} is not an Orpheus project", "{0} — не проект Orpheus"),
    ("{} already exists", "{0} уже существует"),
    (
        "cannot open the project: {}",
        "Не удалось открыть проект: {0}",
    ),
    (
        "cannot create the project: {}",
        "Не удалось создать проект: {0}",
    ),
];

/// Pre-show "fix" actions (`CheckItem::fix`) → what the operator should do.
static FIX: &[(&str, &str, &str)] = &[
    (
        "media.relink",
        "Relink the missing files (Library → Find missing)",
        "Перепривяжите недостающие файлы (Библиотека → Найти недостающие)",
    ),
    (
        "plugins.open",
        "Open the Plugins window",
        "Откройте окно «Плагины»",
    ),
    (
        "settings.audio",
        "Choose the audio device in Settings",
        "Выберите аудиоустройство в настройках",
    ),
    (
        "settings.displays",
        "Connect the monitor/projector or choose its display for the output (Screens tab)",
        "Подключите монитор/проектор или выберите его для выхода (вкладка «Экраны»)",
    ),
    (
        "screens.mapping",
        "Match the screen resolution to the display (Screens tab)",
        "Приведите разрешение экрана к разрешению монитора (вкладка «Экраны»)",
    ),
    (
        "settings.libreoffice",
        "Install LibreOffice or set its path in Settings",
        "Установите LibreOffice или укажите путь к нему в настройках",
    ),
    (
        "settings.pdf_renderer",
        "Install poppler (macOS: brew install poppler; Linux: poppler-utils package; Windows: conda/choco/scoop) or reinstall Orpheus with PDFium",
        "Установите poppler (macOS: brew install poppler; Linux: пакет poppler-utils; Windows: conda/choco/scoop) или переустановите Orpheus с PDFium",
    ),
    (
        "docs.convert_all",
        "Open each presentation once (Presenter View) to convert it",
        "Откройте каждую презентацию (Presenter View), чтобы сконвертировать её",
    ),
];

enum Part<'a> {
    Lit(&'a str),
    Verbatim,
    Translated,
}

fn parse(template: &str) -> Vec<Part<'_>> {
    let mut parts = Vec::new();
    let mut rest = template;
    loop {
        let a = rest.find("{}");
        let b = rest.find("{t}");
        let (at, len, part) = match (a, b) {
            (Some(a), Some(b)) if b < a => (b, 3, Part::Translated),
            (Some(a), _) => (a, 2, Part::Verbatim),
            (None, Some(b)) => (b, 3, Part::Translated),
            (None, None) => {
                if !rest.is_empty() {
                    parts.push(Part::Lit(rest));
                }
                return parts;
            }
        };
        if at > 0 {
            parts.push(Part::Lit(&rest[..at]));
        }
        parts.push(part);
        rest = &rest[at + len..];
    }
}

/// Match `text` against `template`; returns the captured parts (with their kind) and the
/// total literal length (more literal text = more specific match).
fn capture<'t>(template: &str, text: &'t str) -> Option<(Vec<(bool, &'t str)>, usize)> {
    let parts = parse(template);
    let mut caps = Vec::new();
    let mut pos = 0;
    let mut literal = 0;
    let mut i = 0;
    while i < parts.len() {
        match &parts[i] {
            Part::Lit(l) => {
                if !text[pos..].starts_with(l) {
                    return None;
                }
                pos += l.len();
                literal += l.len();
                i += 1;
            }
            Part::Verbatim | Part::Translated => {
                let translated = matches!(parts[i], Part::Translated);
                // The capture runs up to the next literal (or to the end).
                let end = match parts.get(i + 1) {
                    None => text.len(),
                    Some(Part::Lit(l)) => {
                        // The last literal must match at the very end.
                        if i + 2 == parts.len() {
                            if !text.ends_with(l) || text.len() < pos + l.len() {
                                return None;
                            }
                            text.len() - l.len()
                        } else {
                            pos + text[pos..].find(l)?
                        }
                    }
                    Some(_) => return None, // two placeholders in a row are ambiguous
                };
                if end <= pos {
                    return None;
                }
                caps.push((translated, &text[pos..end]));
                pos = end;
                i += 1;
            }
        }
    }
    (pos == text.len()).then_some((caps, literal))
}

fn fill(target: &str, args: &[String]) -> String {
    let mut out = target.to_owned();
    for (i, a) in args.iter().enumerate() {
        out = out.replace(&format!("{{{i}}}"), a);
    }
    out
}

fn has_placeholder(s: &str) -> bool {
    s.contains("{}") || s.contains("{t}")
}

fn translate_ru(text: &str, depth: u8) -> Option<String> {
    if let Some((_, ru)) = RU
        .iter()
        .find(|(en, _)| !has_placeholder(en) && *en == text)
    {
        return Some((*ru).to_owned());
    }
    if depth > 3 {
        return None;
    }
    let (ru, caps, _) = RU
        .iter()
        .filter(|(en, _)| has_placeholder(en))
        .filter_map(|(en, ru)| capture(en, text).map(|(c, lit)| (*ru, c, lit)))
        .max_by_key(|(_, _, lit)| *lit)?;
    let args: Vec<String> = caps
        .into_iter()
        .map(|(tr, a)| {
            if tr {
                translate_ru(a, depth + 1).unwrap_or_else(|| a.to_owned())
            } else {
                a.to_owned()
            }
        })
        .collect();
    Some(fill(ru, &args))
}

/// Translate a message from the core/engines/services into `lang` (`ru`, `en`).
pub fn tr(lang: &str, text: &str) -> String {
    if text.is_empty() || lang != "ru" {
        return text.to_owned();
    }
    translate_ru(text, 0).unwrap_or_else(|| text.to_owned())
}

/// Translate into the current UI language.
pub fn tr_ui(text: &str) -> String {
    tr(crate::i18n::current(), text)
}

/// Human text of a pre-show "fix" action id (unknown ids are returned unchanged).
pub fn fix_label(lang: &str, id: &str) -> String {
    FIX.iter()
        .find(|(k, _, _)| *k == id)
        .map(|(_, en, ru)| if lang == "ru" { *ru } else { *en })
        .unwrap_or(id)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_12_core_messages_are_translated() {
        assert_eq!(tr("ru", "nothing to undo"), "Нечего отменять");
        assert_eq!(tr("en", "nothing to undo"), "nothing to undo");
        assert_eq!(
            tr("ru", "player `main` not found"),
            "Не найдено: плеер «main»"
        );
        assert_eq!(
            tr(
                "ru",
                "`cue.update` changes the project and is blocked in Show mode"
            ),
            "«cue.update» изменяет проект и заблокировано в режиме Show"
        );
        // Nested message inside a template.
        assert_eq!(
            tr("ru", "cue 3 «Intro»: media file «a b.wav» is missing"),
            "Cue 3 «Intro»: Медиафайл «a b.wav» не найден"
        );
        // The most specific template wins (`cue `x` already exists` vs `{t} `{}` …`).
        assert_eq!(tr("ru", "cue `7` already exists"), "Cue «7» уже существует");
        assert_eq!(
            tr("ru", "bus `B` already exists"),
            "Уже существует: шина «B»"
        );
        assert_eq!(
            tr("ru", "Projector: screen 1920×1080, display 1280×720"),
            "Projector: экран 1920×1080, монитор 1280×720"
        );
        assert_eq!(
            tr("ru", "playlist «Вечер» is locked"),
            "Заблокировано: плейлист «Вечер»"
        );
        // Unknown text passes through.
        assert_eq!(tr("ru", "something new"), "something new");
        assert_eq!(tr("ru", ""), "");
        assert_eq!(
            fix_label("ru", "settings.audio"),
            "Выберите аудиоустройство в настройках"
        );
        assert_eq!(fix_label("en", "x.y"), "x.y");
    }

    #[test]
    fn ui_07_message_catalogue_is_well_formed() {
        for (en, ru) in RU {
            let n = parse(en)
                .iter()
                .filter(|p| !matches!(p, Part::Lit(_)))
                .count();
            for i in 0..n {
                assert!(
                    ru.contains(&format!("{{{i}}}")),
                    "{en} → {ru}: missing {{{i}}}"
                );
            }
            assert!(
                !ru.contains(&format!("{{{n}}}")),
                "{en} → {ru}: extra {{{n}}}"
            );
            assert!(!has_placeholder(ru), "{ru}: use {{0}}, {{1}}…");
            let parts = parse(en);
            assert!(
                parts
                    .windows(2)
                    .all(|w| matches!(w[0], Part::Lit(_)) || matches!(w[1], Part::Lit(_))),
                "{en}: two placeholders in a row"
            );
        }
        let mut keys: Vec<_> = RU.iter().map(|(en, _)| *en).collect();
        keys.sort_unstable();
        let before = keys.len();
        keys.dedup();
        assert_eq!(before, keys.len(), "duplicate English keys");
    }
}
