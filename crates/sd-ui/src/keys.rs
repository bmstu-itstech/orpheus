//! Keyboard handling (UI-10, CUE-15, DOC-30, CTL-40/41).
//!
//! The QML root forwards key presses that no control consumed (`Qt.Key` code + modifiers);
//! this module turns them into a [`UiAction`]:
//! 1. built-in application shortcuts (save, undo/redo, help, palette, cue-list arrows, delete);
//! 2. otherwise the *mapping* layer (project mappings + default profiles from `sd-io-control`,
//!    reached through [`crate::UiServices::resolve_key`]) in a context order that depends on
//!    the focused area. `Esc` resolves to `transport.stop` (never Panic, SAFE-02).
//!
//! Key names are the physical, layout independent names of CTL-41 (`Space`, `PageDown`, `B`,
//! `Period`…). Letters typed with the Russian ЙЦУКЕН layout are mapped back to the Latin key on
//! the same physical position, so `И` is `B` (black screen) and `Ы` + Cmd is `S` (save).

use sd_model::CommandPayload;
use sd_model::entities::MappingContext;

// Qt::Key values (qnamespace.h).
const KEY_ESCAPE: i32 = 0x0100_0000;
const KEY_TAB: i32 = 0x0100_0001;
const KEY_BACKSPACE: i32 = 0x0100_0003;
const KEY_RETURN: i32 = 0x0100_0004;
const KEY_ENTER: i32 = 0x0100_0005;
const KEY_INSERT: i32 = 0x0100_0006;
const KEY_DELETE: i32 = 0x0100_0007;
const KEY_HOME: i32 = 0x0100_0010;
const KEY_END: i32 = 0x0100_0011;
const KEY_LEFT: i32 = 0x0100_0012;
const KEY_UP: i32 = 0x0100_0013;
const KEY_RIGHT: i32 = 0x0100_0014;
const KEY_DOWN: i32 = 0x0100_0015;
const KEY_PAGE_UP: i32 = 0x0100_0016;
const KEY_PAGE_DOWN: i32 = 0x0100_0017;
const KEY_F1: i32 = 0x0100_0030;
const KEY_F35: i32 = 0x0100_0052;

// Qt::KeyboardModifier values. On macOS Qt reports Cmd as Control and Ctrl as Meta, so
// "Ctrl/Cmd+S" is simply ControlModifier on every platform.
pub const SHIFT: i32 = 0x0200_0000;
pub const CONTROL: i32 = 0x0400_0000;
pub const ALT: i32 = 0x0800_0000;
pub const META: i32 = 0x1000_0000;

/// Where the key was pressed — decides the mapping context order (CTL-40).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyArea {
    /// Main window, Edit mode (cue list has the keyboard by default).
    Main,
    /// Show mode window.
    Show,
    /// Presenter View window / panel.
    Presenter,
    /// Player tab.
    Player,
}

impl KeyArea {
    pub fn parse(s: &str) -> Self {
        match s {
            "show" => Self::Show,
            "presenter" => Self::Presenter,
            "player" => Self::Player,
            _ => Self::Main,
        }
    }

    /// Mapping contexts tried in order.
    pub fn contexts(self) -> &'static [MappingContext] {
        use MappingContext as M;
        match self {
            Self::Main | Self::Show => &[M::CueList, M::Presenter, M::Global],
            Self::Presenter => &[M::Presenter, M::Global, M::CueList],
            Self::Player => &[M::Player, M::CueList, M::Presenter, M::Global],
        }
    }
}

/// What the UI should do for a key press.
#[allow(clippy::large_enum_variant)] // short-lived value, never stored in bulk
#[derive(Debug, Clone, PartialEq)]
pub enum UiAction {
    Save,
    Undo,
    Redo,
    CommandPalette,
    ShortcutHelp,
    /// Move the standby pointer (cue list arrows, CUE-15).
    StandbyPrev,
    StandbyNext,
    /// Remove the selected cue (Edit mode only; the core rejects it in Show mode).
    DeleteSelected,
    /// Create a new Cue List (`Ctrl/Cmd+Shift+N`; QML supplies the translated name).
    NewCueList,
    /// Send this command through the core.
    Command(CommandPayload),
    None,
}

impl UiAction {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Save => "save",
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::CommandPalette => "palette",
            Self::ShortcutHelp => "help",
            Self::StandbyPrev => "standby_prev",
            Self::StandbyNext => "standby_next",
            Self::DeleteSelected => "delete",
            Self::NewCueList => "cuelist.new",
            Self::Command(_) => "command",
            Self::None => "",
        }
    }
}

/// ЙЦУКЕН → physical Latin key (CTL-41).
fn cyrillic_to_latin(c: char) -> Option<&'static str> {
    let lower: String = c.to_lowercase().collect();
    Some(match lower.as_str() {
        "й" => "Q",
        "ц" => "W",
        "у" => "E",
        "к" => "R",
        "е" => "T",
        "н" => "Y",
        "г" => "U",
        "ш" => "I",
        "щ" => "O",
        "з" => "P",
        "х" => "BracketLeft",
        "ъ" => "BracketRight",
        "ф" => "A",
        "ы" => "S",
        "в" => "D",
        "а" => "F",
        "п" => "G",
        "р" => "H",
        "о" => "J",
        "л" => "K",
        "д" => "L",
        "ж" => "Semicolon",
        "э" => "Apostrophe",
        "я" => "Z",
        "ч" => "X",
        "с" => "C",
        "м" => "V",
        "и" => "B",
        "т" => "N",
        "ь" => "M",
        "б" => "Comma",
        "ю" => "Period",
        "ё" => "QuoteLeft",
        _ => return None,
    })
}

/// Qt key code → CTL-41 key name (empty if the key is not bindable, e.g. a bare modifier).
pub fn key_name(key: i32) -> String {
    let s = match key {
        KEY_ESCAPE => "Escape",
        KEY_TAB => "Tab",
        KEY_BACKSPACE => "Backspace",
        KEY_RETURN => "Return",
        KEY_ENTER => "Enter",
        KEY_INSERT => "Insert",
        KEY_DELETE => "Delete",
        KEY_HOME => "Home",
        KEY_END => "End",
        KEY_LEFT => "Left",
        KEY_UP => "Up",
        KEY_RIGHT => "Right",
        KEY_DOWN => "Down",
        KEY_PAGE_UP => "PageUp",
        KEY_PAGE_DOWN => "PageDown",
        0x20 => "Space",
        0x27 => "Apostrophe",
        0x2c => "Comma",
        0x2d => "Minus",
        0x2e => "Period",
        0x2f => "Slash",
        0x3b => "Semicolon",
        0x3d => "Equal",
        0x5b => "BracketLeft",
        0x5d => "BracketRight",
        0x60 => "QuoteLeft",
        k if (KEY_F1..=KEY_F35).contains(&k) => return format!("F{}", k - KEY_F1 + 1),
        k if (0x30..=0x39).contains(&k) || (0x41..=0x5a).contains(&k) => {
            return char::from_u32(k as u32)
                .map(String::from)
                .unwrap_or_default();
        }
        k => {
            return char::from_u32(k as u32)
                .and_then(cyrillic_to_latin)
                .map(str::to_owned)
                .unwrap_or_default();
        }
    };
    s.to_owned()
}

/// Modifier names as stored in mappings (`Ctrl`, `Shift`, `Alt`, `Meta`).
pub fn modifier_names(mods: i32) -> Vec<String> {
    let mut v = Vec::new();
    if mods & CONTROL != 0 {
        v.push("Ctrl".to_owned());
    }
    if mods & SHIFT != 0 {
        v.push("Shift".to_owned());
    }
    if mods & ALT != 0 {
        v.push("Alt".to_owned());
    }
    if mods & META != 0 {
        v.push("Meta".to_owned());
    }
    v
}

/// Decide what a key press does. `resolve` is the mapping layer (project + default profiles).
pub fn action_for(
    key: i32,
    mods: i32,
    area: KeyArea,
    resolve: impl Fn(&str, &[String], MappingContext) -> Option<CommandPayload>,
) -> UiAction {
    let name = key_name(key);
    if name.is_empty() {
        return UiAction::None;
    }
    let ctrl = mods & CONTROL != 0;
    let shift = mods & SHIFT != 0;
    if ctrl {
        match (name.as_str(), shift) {
            ("S", false) => return UiAction::Save,
            ("Z", false) => return UiAction::Undo,
            ("Z", true) | ("Y", false) => return UiAction::Redo,
            ("K", false) => return UiAction::CommandPalette,
            ("N", true) => return UiAction::NewCueList,
            ("Slash", _) => return UiAction::ShortcutHelp,
            _ => {}
        }
    }
    if name == "F1" && mods == 0 {
        return UiAction::ShortcutHelp;
    }
    let names = modifier_names(mods);
    let mut contexts = area.contexts().iter();
    // The area's first context (cue list in the main/show windows) wins…
    if let Some(ctx) = contexts.next() {
        if let Some(cmd) = resolve(&name, &names, *ctx) {
            return UiAction::Command(cmd);
        }
    }
    // …then the cue-list built-ins (arrows move the standby pointer, CUE-15), so they are
    // not taken by the presentation profile (which also binds ↑/↓)…
    if mods == 0 && matches!(area, KeyArea::Main | KeyArea::Show) {
        match name.as_str() {
            "Up" => return UiAction::StandbyPrev,
            "Down" => return UiAction::StandbyNext,
            "Delete" | "Backspace" if area == KeyArea::Main => return UiAction::DeleteSelected,
            _ => {}
        }
    }
    // …then the remaining contexts.
    for ctx in contexts {
        if let Some(cmd) = resolve(&name, &names, *ctx) {
            return UiAction::Command(cmd);
        }
    }
    UiAction::None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mirrors the default profiles of `sd-io-control` (cue list + presentation, DOC-30).
    fn defaults(key: &str, mods: &[String], ctx: MappingContext) -> Option<CommandPayload> {
        if !mods.is_empty() {
            return None;
        }
        let p = || "presenter".to_owned();
        match (ctx, key) {
            (MappingContext::CueList, "Space") => Some(CommandPayload::Go),
            (MappingContext::CueList, "Escape") => Some(CommandPayload::StopAll { fade_us: None }),
            (MappingContext::Presenter, "PageDown" | "Right" | "Down" | "Space" | "Return") => {
                Some(CommandPayload::DocNext { target: p() })
            }
            (MappingContext::Presenter, "PageUp" | "Left" | "Up" | "Backspace") => {
                Some(CommandPayload::DocPrev { target: p() })
            }
            (MappingContext::Presenter, "B" | "Period") => Some(CommandPayload::DocBlack {
                target: p(),
                on: None,
            }),
            (MappingContext::Presenter, "W" | "Comma") => Some(CommandPayload::DocWhite {
                target: p(),
                on: None,
            }),
            _ => None,
        }
    }

    #[test]
    fn ctl_41_key_names() {
        assert_eq!(key_name(0x20), "Space");
        assert_eq!(key_name(0x42), "B");
        assert_eq!(key_name(0x2e), "Period");
        assert_eq!(key_name(KEY_PAGE_DOWN), "PageDown");
        assert_eq!(key_name(KEY_F1 + 4), "F5");
        assert_eq!(key_name(0x0418), "B", "Cyrillic И is the B key");
        assert_eq!(key_name(0x044b), "S", "ы is the S key");
        assert_eq!(key_name(0x0100_0020), "", "bare Shift is not bindable");
    }

    #[test]
    fn cue_15_space_go_escape_stop_never_panic() {
        assert_eq!(
            action_for(0x20, 0, KeyArea::Main, defaults),
            UiAction::Command(CommandPayload::Go)
        );
        let esc = action_for(KEY_ESCAPE, 0, KeyArea::Main, defaults);
        assert_eq!(
            esc,
            UiAction::Command(CommandPayload::StopAll { fade_us: None })
        );
        assert!(!matches!(
            esc,
            UiAction::Command(CommandPayload::Panic { .. })
        ));
        assert_eq!(
            action_for(KEY_DOWN, 0, KeyArea::Main, defaults),
            UiAction::StandbyNext
        );
        assert_eq!(
            action_for(KEY_UP, 0, KeyArea::Show, defaults),
            UiAction::StandbyPrev
        );
        assert_eq!(
            action_for(KEY_DELETE, 0, KeyArea::Main, defaults),
            UiAction::DeleteSelected
        );
        assert_eq!(
            action_for(KEY_DELETE, 0, KeyArea::Show, defaults),
            UiAction::None
        );
    }

    #[test]
    fn doc_30_presentation_keys_in_main_and_presenter() {
        let black = UiAction::Command(CommandPayload::DocBlack {
            target: "presenter".into(),
            on: None,
        });
        assert_eq!(action_for(0x42, 0, KeyArea::Main, defaults), black);
        assert_eq!(action_for(0x0418, 0, KeyArea::Show, defaults), black);
        assert_eq!(
            action_for(KEY_PAGE_DOWN, 0, KeyArea::Main, defaults),
            UiAction::Command(CommandPayload::DocNext {
                target: "presenter".into()
            })
        );
        // Space is "next slide" in the Presenter View, GO elsewhere.
        assert_eq!(
            action_for(0x20, 0, KeyArea::Presenter, defaults),
            UiAction::Command(CommandPayload::DocNext {
                target: "presenter".into()
            })
        );
        // ...and Escape still stops everything there.
        assert_eq!(
            action_for(KEY_ESCAPE, 0, KeyArea::Presenter, defaults),
            UiAction::Command(CommandPayload::StopAll { fade_us: None })
        );
    }

    #[test]
    fn ui_10_app_shortcuts() {
        assert_eq!(
            action_for(0x53, CONTROL, KeyArea::Main, defaults),
            UiAction::Save
        );
        assert_eq!(
            action_for(0x0444 + 0x7, CONTROL, KeyArea::Main, defaults),
            UiAction::Save
        );
        assert_eq!(
            action_for(0x5a, CONTROL, KeyArea::Main, defaults),
            UiAction::Undo
        );
        assert_eq!(
            action_for(0x5a, CONTROL | SHIFT, KeyArea::Main, defaults),
            UiAction::Redo
        );
        assert_eq!(
            action_for(0x4b, CONTROL, KeyArea::Main, defaults),
            UiAction::CommandPalette
        );
        assert_eq!(
            action_for(KEY_F1, 0, KeyArea::Main, defaults),
            UiAction::ShortcutHelp
        );
        // Shift+Space is not GO (modifiers matter).
        assert_eq!(
            action_for(0x20, SHIFT, KeyArea::Main, defaults),
            UiAction::None
        );
        assert_eq!(modifier_names(CONTROL | SHIFT), vec!["Ctrl", "Shift"]);
        // New Cue List: Ctrl/Cmd+Shift+N, also with the Russian layout (Т = N).
        assert_eq!(
            action_for(0x4e, CONTROL | SHIFT, KeyArea::Main, defaults),
            UiAction::NewCueList
        );
        assert_eq!(
            action_for(0x0422, CONTROL | SHIFT, KeyArea::Main, defaults),
            UiAction::NewCueList
        );
        assert_eq!(UiAction::NewCueList.name(), "cuelist.new");
    }
}
