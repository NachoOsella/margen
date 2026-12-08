//! Settings → Vim: the master switch, where Vim works, how it behaves, and the vault's own key
//! mappings for each mode and context.
//!
//! Every control writes one key of `[vim]` and applies at once. Mappings are written in Vim's
//! notation (`H`, `gp`, `<C-d>`) and checked with `core_vim::parse_sequence` before they are
//! saved, so a typo is reported here rather than silently ignored when the engine reads it.

use std::collections::BTreeMap;

use core_config::{
    VIM_MAX_ESCAPE_TIMEOUT_MS, VIM_MAX_HALF_PAGE_RATIO, VIM_MAX_SCROLL_STEP_LINES,
    VIM_MIN_ESCAPE_TIMEOUT_MS, VIM_MIN_HALF_PAGE_RATIO, VIM_MIN_SCROLL_STEP_LINES, Vim,
};
use rune::{Color, El, TextEdit, Tx, col, el, row, spacer, text};

use crate::State;
use crate::i18n::{self, Msg, t};
use crate::settings::controls::{self, Slider};
use crate::theme::Theme;

/// A table of custom mappings: the three editor modes, the reader and the explorer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keymap {
    Normal,
    Visual,
    Insert,
    Reading,
    Navigation,
}

impl Keymap {
    pub const ALL: [Keymap; 5] = [
        Keymap::Normal,
        Keymap::Visual,
        Keymap::Insert,
        Keymap::Reading,
        Keymap::Navigation,
    ];

    /// The `[vim.<section>]` table the mappings live in.
    pub fn section(self) -> &'static str {
        match self {
            Keymap::Normal => "normal",
            Keymap::Visual => "visual",
            Keymap::Insert => "insert",
            Keymap::Reading => "reading",
            Keymap::Navigation => "navigation",
        }
    }

    fn label(self) -> Msg {
        match self {
            Keymap::Normal => Msg::VimContextNormal,
            Keymap::Visual => Msg::VimContextVisual,
            Keymap::Insert => Msg::VimContextInsert,
            Keymap::Reading => Msg::VimContextReading,
            Keymap::Navigation => Msg::VimContextNavigation,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Keymap::Normal => "settings:vim-keymap:context:normal",
            Keymap::Visual => "settings:vim-keymap:context:visual",
            Keymap::Insert => "settings:vim-keymap:context:insert",
            Keymap::Reading => "settings:vim-keymap:context:reading",
            Keymap::Navigation => "settings:vim-keymap:context:navigation",
        }
    }

    /// The action ids a reader or explorer mapping may target, with their default keys. Editor
    /// mappings target keys instead.
    fn actions(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Keymap::Reading => core_vim::READING_ACTIONS,
            Keymap::Navigation => core_vim::NAV_ACTIONS,
            _ => &[],
        }
    }

    /// The chips the page offers under the table: the reader's and explorer's action ids, and
    /// the editor's named actions in Normal mode, where `save` or `focus_explorer` are mapped.
    fn reference(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Keymap::Normal => core_vim::EDITOR_ACTIONS,
            other => other.actions(),
        }
    }

    pub fn map(self, vim: &Vim) -> &BTreeMap<String, String> {
        match self {
            Keymap::Normal => &vim.normal,
            Keymap::Visual => &vim.visual,
            Keymap::Insert => &vim.insert,
            Keymap::Reading => &vim.reading,
            Keymap::Navigation => &vim.navigation,
        }
    }

    fn map_mut(self, vim: &mut Vim) -> &mut BTreeMap<String, String> {
        match self {
            Keymap::Normal => &mut vim.normal,
            Keymap::Visual => &mut vim.visual,
            Keymap::Insert => &mut vim.insert,
            Keymap::Reading => &mut vim.reading,
            Keymap::Navigation => &mut vim.navigation,
        }
    }
}

/// The page's typed state: the escape sequence and the mapping being added.
pub struct VimForm {
    pub escape: TextEdit,
    /// The escape sequence typed last is not two printable characters.
    pub escape_invalid: bool,
    pub keymap: Keymap,
    pub keys: TextEdit,
    pub target: TextEdit,
    pub error: Option<String>,
}

impl VimForm {
    pub fn new(vim: &Vim) -> Self {
        Self {
            escape: TextEdit::new(vim.escape_sequence.clone()),
            escape_invalid: false,
            keymap: Keymap::Normal,
            keys: TextEdit::default(),
            target: TextEdit::default(),
            error: None,
        }
    }
}

const ENABLED: [&str; 2] = ["vim", "enabled"];
const ESCAPE_SEQUENCE: [&str; 2] = ["vim", "escape_sequence"];
const ESCAPE_TIMEOUT: [&str; 2] = ["vim", "escape_timeout_ms"];
const SCROLL_STEP: [&str; 2] = ["vim", "scroll_step_lines"];
const HALF_PAGE: [&str; 2] = ["vim", "scroll_half_page_ratio"];

/// Whether `value` is a valid escape sequence: empty, or two printable non-space ASCII keys, as
/// `core-config` reads it.
pub fn valid_escape(value: &str) -> bool {
    value.is_empty() || (value.len() == 2 && value.bytes().all(|byte| byte.is_ascii_graphic()))
}

pub fn view(theme: &Theme, state: &State) -> El {
    let vim = &state.settings.config.vim;
    let master = controls::section(theme, t(Msg::VimSectionMode))
        .row(
            theme,
            controls::setting_row(
                theme,
                "vim-enabled",
                t(Msg::VimEnable),
                t(Msg::VimEnableHelp),
                controls::toggle(
                    theme,
                    "settings:toggle:vim-enabled",
                    t(Msg::VimEnable),
                    vim.enabled,
                    |state| {
                        let next = !state.settings.config.vim.enabled;
                        state.set_setting(&ENABLED, next.into(), |config| {
                            config.vim.enabled = next;
                        });
                        let start_insert = state.settings.config.vim.start_in_insert_mode;
                        state.vim.reset(start_insert);
                    },
                ),
            ),
        )
        .build();

    let contexts = controls::section(theme, t(Msg::VimContexts))
        .row(
            theme,
            switch(
                theme,
                Switch {
                    key: "vim-editor-motions",
                    field: "editor_motions",
                    name: Msg::VimEditorMotions,
                    help: Msg::VimEditorMotionsHelp,
                    on: vim.editor_motions,
                    enabled: vim.enabled,
                },
                |vim| &mut vim.editor_motions,
            ),
        )
        .row(
            theme,
            switch(
                theme,
                Switch {
                    key: "vim-reading-motions",
                    field: "reading_motions",
                    name: Msg::VimReadingMotions,
                    help: Msg::VimReadingMotionsHelp,
                    on: vim.reading_motions,
                    enabled: vim.enabled,
                },
                |vim| &mut vim.reading_motions,
            ),
        )
        .row(
            theme,
            switch(
                theme,
                Switch {
                    key: "vim-navigation-motions",
                    field: "navigation_motions",
                    name: Msg::VimNavigationMotions,
                    help: Msg::VimNavigationMotionsHelp,
                    on: vim.navigation_motions,
                    enabled: vim.enabled,
                },
                |vim| &mut vim.navigation_motions,
            ),
        )
        .build();

    col()
        .key("settings:vim")
        .w_full()
        .gap(28.0)
        .child(master)
        .child(contexts)
        .child(behavior(theme, state))
        .child(keymaps(theme, state))
}

struct Switch {
    key: &'static str,
    field: &'static str,
    name: Msg,
    help: Msg,
    on: bool,
    /// Dimmed while Vim is off; the value can still be changed for when it is turned on.
    enabled: bool,
}

/// A `[vim]` boolean as a toggle row.
fn switch(theme: &Theme, spec: Switch, field: fn(&mut Vim) -> &mut bool) -> El {
    let Switch {
        key,
        field: name_in_file,
        name,
        help,
        on,
        enabled,
    } = spec;
    let row = controls::setting_row(
        theme,
        key,
        t(name),
        t(help),
        controls::toggle(
            theme,
            &format!("settings:toggle:{key}"),
            t(name),
            on,
            move |state| {
                let next = !*field(&mut state.settings.config.vim);
                state.set_setting(&["vim", name_in_file], next.into(), move |config| {
                    *field(&mut config.vim) = next;
                });
            },
        ),
    );
    if enabled { row } else { row.opacity(0.6) }
}

fn behavior(theme: &Theme, state: &State) -> El {
    let vim = &state.settings.config.vim;
    let form = &state.settings.vim;
    let escape_help = if form.escape_invalid {
        t(Msg::VimEscapeInvalid)
    } else {
        t(Msg::VimEscapeSequenceHelp)
    };
    let escape_field = controls::text_field(
        theme,
        "settings:text:vim-escape-sequence",
        t(Msg::VimEscapeSequence),
        &form.escape,
        "jk",
        true,
        |state| &mut state.settings.vim.escape,
        commit_escape,
    )
    .w(96.0)
    .min_w(96.0);
    let escape_field = if form.escape_invalid {
        escape_field.border(1.0, theme.text_error)
    } else {
        escape_field
    };
    let lines = |count: u32| {
        i18n::fill(
            if count == 1 {
                Msg::VimLineOne
            } else {
                Msg::VimLineMany
            },
            &count.to_string(),
        )
    };
    controls::section(theme, t(Msg::VimBehavior))
        .row(
            theme,
            switch(
                theme,
                Switch {
                    key: "vim-start-insert",
                    field: "start_in_insert_mode",
                    name: Msg::VimStartInsert,
                    help: Msg::VimStartInsertHelp,
                    on: vim.start_in_insert_mode,
                    enabled: vim.enabled,
                },
                |vim| &mut vim.start_in_insert_mode,
            ),
        )
        .row(
            theme,
            switch(
                theme,
                Switch {
                    key: "vim-system-clipboard",
                    field: "use_system_clipboard",
                    name: Msg::VimSystemClipboard,
                    help: Msg::VimSystemClipboardHelp,
                    on: vim.use_system_clipboard,
                    enabled: vim.enabled,
                },
                |vim| &mut vim.use_system_clipboard,
            ),
        )
        .row(
            theme,
            switch(
                theme,
                Switch {
                    key: "vim-show-indicator",
                    field: "show_mode_indicator",
                    name: Msg::VimShowIndicator,
                    help: Msg::VimShowIndicatorHelp,
                    on: vim.show_mode_indicator,
                    enabled: vim.enabled,
                },
                |vim| &mut vim.show_mode_indicator,
            ),
        )
        .row(
            theme,
            controls::setting_row(
                theme,
                "vim-escape-sequence",
                t(Msg::VimEscapeSequence),
                escape_help,
                escape_field,
            ),
        )
        .row(
            theme,
            controls::setting_row(
                theme,
                "vim-escape-timeout",
                t(Msg::VimEscapeTimeout),
                t(Msg::VimEscapeTimeoutHelp),
                controls::slider(
                    theme,
                    Slider {
                        key: "settings:slider:vim-escape-timeout",
                        label: t(Msg::VimEscapeTimeout),
                        value: vim.escape_timeout_ms as f32,
                        min: VIM_MIN_ESCAPE_TIMEOUT_MS as f32,
                        max: VIM_MAX_ESCAPE_TIMEOUT_MS as f32,
                        step: 25.0,
                        display: format!("{} ms", vim.escape_timeout_ms),
                        enabled: true,
                    },
                    |state, value| {
                        state
                            .preview_setting(|config| config.vim.escape_timeout_ms = millis(value));
                    },
                    |state, value| {
                        let ms = millis(value);
                        state.set_setting(&ESCAPE_TIMEOUT, (ms as i64).into(), |config| {
                            config.vim.escape_timeout_ms = ms;
                        });
                    },
                ),
            ),
        )
        .row(
            theme,
            controls::setting_row(
                theme,
                "vim-scroll-step",
                t(Msg::VimScrollStep),
                t(Msg::VimScrollStepHelp),
                controls::slider(
                    theme,
                    Slider {
                        key: "settings:slider:vim-scroll-step",
                        label: t(Msg::VimScrollStep),
                        value: vim.scroll_step_lines as f32,
                        min: VIM_MIN_SCROLL_STEP_LINES as f32,
                        max: VIM_MAX_SCROLL_STEP_LINES as f32,
                        step: 1.0,
                        display: lines(vim.scroll_step_lines),
                        enabled: true,
                    },
                    |state, value| {
                        state.preview_setting(|config| {
                            config.vim.scroll_step_lines = step_lines(value);
                        });
                    },
                    |state, value| {
                        let step = step_lines(value);
                        state.set_setting(&SCROLL_STEP, i64::from(step).into(), |config| {
                            config.vim.scroll_step_lines = step;
                        });
                    },
                ),
            ),
        )
        .row(
            theme,
            controls::setting_row(
                theme,
                "vim-half-page",
                t(Msg::VimHalfPage),
                t(Msg::VimHalfPageHelp),
                controls::slider(
                    theme,
                    Slider {
                        key: "settings:slider:vim-half-page",
                        label: t(Msg::VimHalfPage),
                        value: vim.scroll_half_page_ratio,
                        min: VIM_MIN_HALF_PAGE_RATIO,
                        max: VIM_MAX_HALF_PAGE_RATIO,
                        step: 0.05,
                        display: format!("{}%", (vim.scroll_half_page_ratio * 100.0).round()),
                        enabled: true,
                    },
                    |state, value| {
                        state.preview_setting(|config| {
                            config.vim.scroll_half_page_ratio = ratio(value)
                        });
                    },
                    |state, value| {
                        let ratio = ratio(value);
                        state.set_setting(&HALF_PAGE, f64::from(ratio).into(), |config| {
                            config.vim.scroll_half_page_ratio = ratio;
                        });
                    },
                ),
            ),
        )
        .build()
}

fn millis(value: f32) -> u64 {
    (value.round().max(0.0) as u64).clamp(VIM_MIN_ESCAPE_TIMEOUT_MS, VIM_MAX_ESCAPE_TIMEOUT_MS)
}

fn step_lines(value: f32) -> u32 {
    (value.round().max(0.0) as u32).clamp(VIM_MIN_SCROLL_STEP_LINES, VIM_MAX_SCROLL_STEP_LINES)
}

/// The slider's value rounded to the hundredth it steps by, so the file reads `0.55`.
fn ratio(value: f32) -> f32 {
    ((value * 100.0).round() / 100.0).clamp(VIM_MIN_HALF_PAGE_RATIO, VIM_MAX_HALF_PAGE_RATIO)
}

/// Saves the escape sequence typed in the field, or flags it when it is not two keys.
fn commit_escape(state: &mut State) {
    let value = state.settings.vim.escape.text.trim().to_owned();
    if !valid_escape(&value) {
        state.settings.vim.escape_invalid = true;
        return;
    }
    state.settings.vim.escape_invalid = false;
    if value == state.settings.config.vim.escape_sequence {
        return;
    }
    state.set_setting(&ESCAPE_SEQUENCE, value.clone().into(), |config| {
        config.vim.escape_sequence = value;
    });
}

fn keymaps(theme: &Theme, state: &State) -> El {
    let form = &state.settings.vim;
    let keymap = form.keymap;
    let selected = Keymap::ALL.iter().position(|item| *item == keymap);
    let tabs = controls::segments(
        theme,
        t(Msg::VimKeymapContext),
        Keymap::ALL.map(|item| (item.key(), t(item.label()))),
        selected,
        |state, index| {
            let form = &mut state.settings.vim;
            form.keymap = Keymap::ALL[index];
            form.error = None;
        },
    );
    let map = keymap.map(&state.settings.config.vim);
    let reset = controls::button(
        theme,
        "settings:vim-keymap:reset",
        t(Msg::VimKeymapReset),
        false,
    )
    .on_press(|state: &mut State| clear_mappings(state));
    let reset = if map.is_empty() {
        reset.disabled(true).opacity(0.5)
    } else {
        reset
    };

    let mut section = controls::section(theme, t(Msg::VimKeymaps))
        .action(reset)
        .block(
            col()
                .w_full()
                .gap(10.0)
                .pt(10.0)
                .pb(6.0)
                .child(
                    text(t(Msg::VimKeymapsHelp))
                        .font(theme.ui_at(12.0, 400.0).lh(16.0))
                        .color(theme.text_muted)
                        .w_full()
                        .wrap(),
                )
                .child(tabs),
        );

    if map.is_empty() {
        section = section.row(
            theme,
            text(t(Msg::VimKeymapEmpty))
                .key("settings:vim-keymap:empty")
                .font(theme.ui(400.0))
                .color(theme.text_faint)
                .w_full()
                .py(10.0),
        );
    }
    for (index, (keys, target)) in map.iter().enumerate() {
        section = section.row(theme, mapping_row(theme, index, keys, target));
    }
    section = section.row(theme, add_row(theme, state));
    let actions = keymap.reference();
    if !actions.is_empty() {
        section = section.block(action_reference(theme, actions));
    }
    section.build()
}

fn mapping_row(theme: &Theme, index: usize, keys: &str, target: &str) -> El {
    let target_label = if target.is_empty() {
        t(Msg::VimKeymapUnbound).to_owned()
    } else {
        target.to_owned()
    };
    let removed = keys.to_owned();
    row()
        .key(format!("settings:vim-keymap:row:{index}"))
        .w_full()
        .min_h(40.0)
        .py(6.0)
        .gap(12.0)
        .items_center()
        .child(keycap(theme, keys))
        .child(
            text("→")
                .font(theme.ui(400.0))
                .color(theme.text_faint)
                .a11y_hidden(),
        )
        .child(
            text(target_label)
                .font(theme.code())
                .color(if target.is_empty() {
                    theme.text_faint
                } else {
                    theme.text_normal
                })
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            controls::button(
                theme,
                &format!("settings:vim-keymap:remove:{index}"),
                t(Msg::VimKeymapRemove),
                false,
            )
            .label(i18n::fill(Msg::VimKeymapRemoveNamed, keys))
            .on_press(move |state: &mut State| remove_mapping(state, &removed)),
        )
}

/// A key sequence drawn as a small code chip.
fn keycap(theme: &Theme, keys: &str) -> El {
    el().px(7.0)
        .py(2.0)
        .radius(5.0)
        .fill(theme.code_bg)
        .border(1.0, theme.border)
        .child(
            text(keys.to_owned())
                .font(theme.code())
                .color(theme.text_normal)
                .nowrap(),
        )
}

fn add_row(theme: &Theme, state: &State) -> El {
    let form = &state.settings.vim;
    let keys = controls::text_field(
        theme,
        "settings:text:vim-keymap-keys",
        t(Msg::VimKeymapKeys),
        &form.keys,
        t(Msg::VimKeymapKeysPlaceholder),
        true,
        |state| &mut state.settings.vim.keys,
        |_| {},
    )
    // Return in the keys adds the mapping once a target is typed, else it waits for one.
    .on_submit(|state: &mut State, tx: &mut Tx| {
        if state.settings.vim.target.text.trim().is_empty() {
            tx.focus("settings:text:vim-keymap-target", true);
        } else {
            add_mapping(state);
        }
    })
    .grow(1.0)
    .min_w(110.0);
    let target = controls::text_field(
        theme,
        "settings:text:vim-keymap-target",
        t(Msg::VimKeymapTarget),
        &form.target,
        t(Msg::VimKeymapTargetPlaceholder),
        true,
        |state| &mut state.settings.vim.target,
        |_| {},
    )
    .on_submit(|state: &mut State, _: &mut Tx| add_mapping(state))
    .grow(1.0)
    .min_w(110.0);
    let add = controls::button(theme, "settings:vim-keymap:add", t(Msg::VimKeymapAdd), true)
        .on_press(|state: &mut State| add_mapping(state));
    let mut block = col().w_full().gap(6.0).py(10.0).child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(keys)
            .child(target)
            .child(add),
    );
    if let Some(error) = &form.error {
        block = block.child(
            text(error.clone())
                .key("settings:vim-keymap:error")
                .role("alert")
                .font(theme.ui_at(12.0, 400.0).lh(16.0))
                .color(theme.text_error)
                .w_full()
                .wrap(),
        );
    }
    block
}

/// The action ids a reader or explorer mapping can target, each with its default keys. Pressing
/// one puts it in the target field.
fn action_reference(theme: &Theme, actions: &'static [(&'static str, &'static str)]) -> El {
    let mut chips = row().w_full().gap(6.0).flex_wrap();
    for &(id, default) in actions {
        let mut chip = row()
            .key(format!("settings:vim-action:{id}"))
            .role("button")
            .label(id)
            .focusable(true)
            .press_on_return()
            .h(24.0)
            .px(8.0)
            .gap(6.0)
            .items_center()
            .radius(5.0)
            .fill(Color::TRANSPARENT)
            .border(1.0, theme.border)
            .hover_group_pointer()
            .hover_fill(theme.item_hover)
            .press_scale(0.97)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                state.settings.vim.target = TextEdit::new(id);
                tx.focus("settings:text:vim-keymap-keys", true);
            })
            .child(
                text(id)
                    .font(theme.code())
                    .color(theme.text_normal)
                    .nowrap(),
            );
        if !default.is_empty() {
            chip = chip.child(
                text(default)
                    .font(theme.code())
                    .color(theme.text_faint)
                    .nowrap(),
            );
        }
        chips = chips.child(chip);
    }
    col()
        .key("settings:vim-actions")
        .w_full()
        .gap(8.0)
        .pt(10.0)
        .child(
            row().w_full().items_center().child(
                text(t(Msg::VimActions))
                    .font(theme.ui(500.0))
                    .color(theme.text_normal),
            ),
        )
        .child(
            text(t(Msg::VimActionsHelp))
                .font(theme.ui_at(12.0, 400.0).lh(16.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        )
        .child(chips)
        .child(spacer().h(4.0))
}

/// Validates the typed mapping and writes it to the selected table. An existing mapping for the
/// same keys is replaced.
pub fn add_mapping(state: &mut State) {
    let form = &mut state.settings.vim;
    let keys = form.keys.text.trim().to_owned();
    let target = form.target.text.trim().to_owned();
    let keymap = form.keymap;
    if keys.is_empty() {
        form.error = Some(t(Msg::VimKeymapNeedsKeys).to_owned());
        return;
    }
    if !core_vim::parse_sequence(&keys).is_ok_and(|sequence| !sequence.is_empty()) {
        form.error = Some(i18n::fill(Msg::VimKeymapInvalid, &keys));
        return;
    }
    let actions = keymap.actions();
    let target_ok = if actions.is_empty() {
        core_vim::is_editor_action(&target) || core_vim::parse_sequence(&target).is_ok()
    } else {
        target.is_empty() || actions.iter().any(|(id, _)| *id == target)
    };
    if !target_ok {
        form.error = Some(i18n::fill(Msg::VimKeymapInvalid, &target));
        return;
    }
    form.error = None;
    form.keys = TextEdit::default();
    form.target = TextEdit::default();
    let section = keymap.section();
    state.set_setting(&["vim", section, &keys], target.clone().into(), |config| {
        keymap.map_mut(&mut config.vim).insert(keys.clone(), target);
    });
    state
        .vim
        .reset(state.settings.config.vim.start_in_insert_mode);
}

/// Removes the mapping for `keys` from the selected table, so the default applies again.
pub fn remove_mapping(state: &mut State, keys: &str) {
    let keymap = state.settings.vim.keymap;
    if keymap
        .map_mut(&mut state.settings.config.vim)
        .remove(keys)
        .is_some()
    {
        state
            .settings
            .persist_remove(&["vim", keymap.section(), keys]);
    }
    state.settings.vim.error = None;
    state
        .vim
        .reset(state.settings.config.vim.start_in_insert_mode);
}

/// Removes every mapping of the selected table.
fn clear_mappings(state: &mut State) {
    let keymap = state.settings.vim.keymap;
    let keys: Vec<String> = std::mem::take(keymap.map_mut(&mut state.settings.config.vim))
        .into_keys()
        .collect();
    for key in keys {
        state
            .settings
            .persist_remove(&["vim", keymap.section(), &key]);
    }
    state.settings.vim.error = None;
    state
        .vim
        .reset(state.settings.config.vim.start_in_insert_mode);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_sequences_follow_the_config_rule() {
        assert!(valid_escape(""));
        assert!(valid_escape("jk"));
        assert!(!valid_escape("j"));
        assert!(!valid_escape("j k"));
        assert!(!valid_escape("jkl"));
        assert!(!valid_escape("ñk"));
    }

    #[test]
    fn slider_values_round_to_what_the_file_stores() {
        assert_eq!(ratio(0.549_999), 0.55);
        assert_eq!(ratio(0.01), VIM_MIN_HALF_PAGE_RATIO);
        assert_eq!(millis(312.4), 312);
        assert_eq!(millis(10.0), VIM_MIN_ESCAPE_TIMEOUT_MS);
        assert_eq!(step_lines(60.0), VIM_MAX_SCROLL_STEP_LINES);
    }
}
