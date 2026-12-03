//! Editing frontmatter properties from the reading view.
//!
//! The Markdown file stays the source of truth. Each change is one operation (set, remove,
//! rename) that `core_markdown` applies to the tab's frontmatter text, so only the touched lines
//! change and the body is preserved. The tab's editor then saves through its usual autosave: off
//! the UI thread, guarded against external changes, refreshing the index when it lands.
//!
//! A frontmatter block that does not parse as a mapping is shown read-only and never rewritten.

use std::time::Duration;

use core_markdown::{
    EditError, PropertyKind, PropertyValue, can_edit_properties, convert_property, parse,
    remove_property, rename_property, set_property, value_from_text,
};
use rune::{Color, El, Key, KeyEvent, TextEdit, Tx, col, el, icon, row, spacer, text, text_input};

use crate::commands::Command;
use crate::i18n::{Msg, fill, t};
use crate::icons;
use crate::reading::LinkSeq;
use crate::theme::Theme;
use crate::vault::LoadedNote;
use crate::{State, pane_key};

#[derive(Clone)]
enum Change {
    /// A new property, created empty. Refused when the name is taken.
    Add(String),
    /// A new value for a property that exists. Refused when it is gone.
    Set(String, PropertyValue),
    Remove(String),
    Rename(String, String),
}

struct Draft {
    /// The property's name in the file, empty for a row that was just added.
    key: String,
    name: TextEdit,
    value: TextEdit,
    /// One field per element of a list value, so no element is rejoined through a comma string.
    items: Vec<Item>,
    kind: PropertyKind,
    current: PropertyValue,
    /// What the name and value fields held when last committed or loaded.
    committed_name: String,
    committed_value: String,
    /// Nested YAML the model flattens to text: shown, never rewritten from the text field.
    locked: bool,
}

struct Item {
    edit: TextEdit,
    /// What the field held when loaded, or `None` for an element that was just added. Taken from
    /// the field, not the file, because a single-line field drops newlines from what it is given:
    /// an element is only rewritten when the user changed it.
    committed: Option<String>,
}

/// The tab and note a set of drafts was built from.
type Identity = (u64, String, u64);

#[derive(Default)]
pub struct PropsUi {
    /// The tab, note and load the drafts belong to; drafts of anything else are dropped.
    identity: Option<Identity>,
    /// The pane whose properties are being edited.
    editing: Option<usize>,
    drafts: Vec<Draft>,
    /// The row whose type menu is open.
    menu: Option<usize>,
}

impl PropsUi {
    pub fn editing(&self, pane: usize) -> bool {
        self.editing == Some(pane)
    }
}

pub fn commands() -> Vec<Command> {
    vec![Command::new(
        "properties:add",
        "Add file property",
        |state, tx| {
            let pane = state.active_pane;
            state.add_property(pane, tx);
        },
    )]
}

impl State {
    /// Opens the panel on `pane` with a new, empty row focused: the command and the reading
    /// view's "+ Add property" share it.
    pub(crate) fn add_property(&mut self, pane: usize, tx: &mut Tx) {
        if self.pane_note(pane).is_none() {
            return;
        }
        self.begin_editing(pane);
        if self.props.editing == Some(pane) {
            self.add_row(pane, tx);
        }
    }

    fn begin_editing(&mut self, pane: usize) {
        let Some(note) = self.pane_note(pane) else {
            return;
        };
        if !can_edit_properties(&note.source) {
            self.notice = Some(EditError::Unparseable.to_string());
            return;
        }
        self.props.editing = Some(pane);
        self.props.menu = None;
        self.rebuild_drafts();
    }

    fn identity(&self, pane: usize) -> Option<Identity> {
        let tab = self.panes.get(pane)?.tabs.get(self.panes[pane].active)?;
        let note = tab.note.as_ref()?;
        Some((tab.id, note.path.clone(), tab.editor.epoch))
    }

    /// Whether `pane` is editing drafts that still belong to its current note. Drafts of a note
    /// the pane no longer shows are dropped, never applied.
    fn props_live(&mut self, pane: usize) -> bool {
        if self.props.editing != Some(pane) {
            return false;
        }
        if self.props.identity != self.identity(pane) {
            self.end_editing();
            return false;
        }
        true
    }

    fn editing_now(&self, pane: usize) -> bool {
        self.props.editing == Some(pane) && self.props.identity == self.identity(pane)
    }

    /// Per-frame check, so a switched pane stops showing the old drafts without a click.
    pub fn drop_stale_props(&mut self) -> bool {
        let Some(pane) = self.props.editing else {
            return false;
        };
        !self.props_live(pane)
    }

    fn end_editing(&mut self) {
        self.props.editing = None;
        self.props.identity = None;
        self.props.menu = None;
        self.props.drafts.clear();
    }

    fn rebuild_drafts(&mut self) {
        let Some(pane) = self.props.editing else {
            return;
        };
        let drafts = self
            .pane_note(pane)
            .map(|note| {
                note.document
                    .properties
                    .iter()
                    .map(|(key, value)| draft(key, value))
                    .collect()
            })
            .unwrap_or_default();
        self.props.drafts = drafts;
        self.props.identity = self.identity(pane);
        self.props.menu = None;
    }

    fn add_row(&mut self, pane: usize, tx: &mut Tx) {
        if !self.props_live(pane) || self.props.drafts.iter().any(|d| d.key.is_empty()) {
            return;
        }
        self.props.drafts.push(draft("", &PropertyValue::Empty));
        tx.focus(row_key(pane, self.props.drafts.len() - 1, "name"), true);
    }

    /// Applies `change` to the pane's note, in memory, and hands the file to the editor's save.
    fn enqueue(&mut self, pane: usize, change: Change, tx: &mut Tx) {
        if !self.props_live(pane) {
            return;
        }
        let Some(tab) = self
            .panes
            .get_mut(pane)
            .and_then(|pane| pane.tabs.get_mut(pane.active))
        else {
            return;
        };
        let (id, Some(note)) = (tab.id, tab.note.as_mut()) else {
            return;
        };
        let exists = |key: &str| note.document.property(key).is_some();
        let refused = match &change {
            Change::Add(key) if exists(key) => Some(EditError::Duplicate),
            Change::Set(key, _) if !exists(key) => Some(EditError::Missing),
            _ => None,
        };
        if let Some(error) = refused {
            self.notice = Some(error.to_string());
            self.rebuild_drafts();
            return;
        }
        let original = if tab.editor.path == note.path {
            tab.editor.source()
        } else {
            note.source.clone()
        };
        let edited = match &change {
            Change::Add(key) => set_property(&original, key, &PropertyValue::Empty),
            Change::Set(key, value) => set_property(&original, key, value),
            Change::Remove(key) => remove_property(&original, key),
            Change::Rename(old, new) => rename_property(&original, old, new),
        };
        let edited = match edited {
            Ok(edited) => edited,
            Err(error) => {
                self.notice = Some(error.to_string());
                self.rebuild_drafts();
                return;
            }
        };
        let path = note.path.clone();
        note.source = edited;
        note.document = parse(&note.source);
        tab.editor.set_frontmatter(note, tx.clock());
        let source = note.source.clone();
        // Another tab on the same note follows, unless it holds unsaved edits of its own.
        for other in self.panes.iter_mut().flat_map(|pane| pane.tabs.iter_mut()) {
            if other.id != id
                && !other.editor.dirty
                && !other.editor.conflict
                && let Some(note) = other.note.as_mut().filter(|note| note.path == path)
            {
                note.source = source.clone();
                note.document = parse(&source);
                other.editor.load(note);
            }
        }
        if self.is_sync() {
            self.save_tab(id, tx.clock());
        } else {
            tx.wake_after(Duration::from_millis(1));
        }
        self.rebuild_drafts();
    }

    fn commit_name(&mut self, pane: usize, index: usize, tx: &mut Tx) {
        if !self.props_live(pane) {
            return;
        }
        let Some(draft) = self.props.drafts.get_mut(index) else {
            return;
        };
        let name = draft.name.text.trim().to_owned();
        if name == draft.committed_name.trim() {
            return;
        }
        draft.committed_name = name.clone();
        let change = if draft.key.is_empty() {
            if name.is_empty() {
                return;
            }
            let existing = self.props.drafts.iter().position(|other| other.key == name);
            if let Some(existing) = existing {
                // Never overwrite: drop the new row and move to the value that is there.
                self.props.drafts.remove(index);
                let existing = existing - usize::from(existing > index);
                self.notice = Some(crate::i18n::fill(crate::i18n::Msg::PropertyExists, &name));
                tx.focus(row_key(pane, existing, "value"), true);
                return;
            }
            Change::Add(name)
        } else if name.is_empty() {
            draft.name.replace_text(draft.key.clone());
            draft.committed_name = draft.key.clone();
            self.notice = Some(crate::i18n::t(crate::i18n::Msg::PropertyNeedsName).to_owned());
            return;
        } else {
            Change::Rename(draft.key.clone(), name)
        };
        self.enqueue(pane, change, tx);
    }

    fn commit_value(&mut self, pane: usize, index: usize, tx: &mut Tx) {
        if !self.props_live(pane) {
            return;
        }
        let Some(draft) = self.props.drafts.get_mut(index) else {
            return;
        };
        if draft.key.is_empty() || draft.locked || draft.value.text == draft.committed_value {
            return;
        }
        draft.committed_value = draft.value.text.clone();
        match value_from_text(draft.kind, &draft.value.text) {
            Ok(value) => {
                let key = draft.key.clone();
                self.enqueue(pane, Change::Set(key, value), tx);
            }
            Err(error) => self.notice = Some(error.to_string()),
        }
    }

    fn set_kind(&mut self, pane: usize, index: usize, kind: PropertyKind, tx: &mut Tx) {
        if !self.props_live(pane) {
            return;
        }
        self.props.menu = None;
        let Some(draft) = self.props.drafts.get_mut(index) else {
            return;
        };
        if draft.key.is_empty() || draft.locked {
            draft.kind = kind;
            return;
        }
        let value = convert_property(&draft.current, kind);
        let key = draft.key.clone();
        self.enqueue(pane, Change::Set(key, value), tx);
    }

    /// Writes the list with element `item` replaced, appended (`None` when it is new) or removed.
    fn commit_item(&mut self, pane: usize, index: usize, item: usize, remove: bool, tx: &mut Tx) {
        if !self.props_live(pane) {
            return;
        }
        let Some(draft) = self.props.drafts.get_mut(index) else {
            return;
        };
        let PropertyValue::List(mut list) = draft.current.clone() else {
            return;
        };
        let Some(field) = draft.items.get(item) else {
            return;
        };
        match (&field.committed, remove) {
            (None, true) => {
                draft.items.remove(item);
                return;
            }
            (None, false) if field.edit.text.is_empty() => return,
            (None, false) => list.push(field.edit.text.clone()),
            (Some(_), true) if item < list.len() => {
                list.remove(item);
            }
            (Some(committed), false) if *committed != field.edit.text && item < list.len() => {
                list[item] = field.edit.text.clone();
            }
            _ => return,
        }
        let key = draft.key.clone();
        self.enqueue(pane, Change::Set(key, PropertyValue::List(list)), tx);
    }

    fn add_item(&mut self, pane: usize, index: usize, tx: &mut Tx) {
        if !self.props_live(pane) {
            return;
        }
        let Some(draft) = self.props.drafts.get_mut(index) else {
            return;
        };
        if draft
            .items
            .last()
            .is_some_and(|item| item.committed.is_none())
        {
            return;
        }
        draft.items.push(Item {
            edit: TextEdit::default(),
            committed: None,
        });
        tx.focus(
            row_key(pane, index, &format!("item-{}", draft.items.len() - 1)),
            true,
        );
    }

    fn remove_row(&mut self, pane: usize, index: usize, tx: &mut Tx) {
        if !self.props_live(pane) {
            return;
        }
        let Some(draft) = self.props.drafts.get(index) else {
            return;
        };
        if draft.key.is_empty() {
            self.props.drafts.remove(index);
            return;
        }
        let key = draft.key.clone();
        self.enqueue(pane, Change::Remove(key), tx);
    }
}

fn draft(key: &str, value: &PropertyValue) -> Draft {
    let mut name = TextEdit::default();
    name.replace_text(key);
    let mut field = TextEdit::default();
    let value_text = value.text();
    field.replace_text(value_text.clone());
    let items = match value {
        PropertyValue::List(list) => list
            .iter()
            .map(|text| {
                let mut edit = TextEdit::default();
                edit.replace_text(text.clone());
                let committed = Some(edit.text.clone());
                Item { edit, committed }
            })
            .collect(),
        _ => Vec::new(),
    };
    Draft {
        key: key.to_owned(),
        name,
        value: field,
        items,
        kind: PropertyKind::of(value),
        current: value.clone(),
        committed_name: key.to_owned(),
        committed_value: value_text,
        locked: is_structured(value),
    }
}

fn is_structured(value: &PropertyValue) -> bool {
    let structured = |text: &str| {
        let text = text.trim_start();
        text.starts_with('{') || (text.starts_with('[') && !text.starts_with("[["))
    };
    match value {
        PropertyValue::Text(text) => structured(text),
        PropertyValue::List(items) => items.iter().any(|item| structured(item)),
        _ => false,
    }
}

fn row_key(pane: usize, index: usize, part: &str) -> String {
    pane_key(pane, &format!("prop-{index}:{part}"))
}

/// The heading row: the title and the Edit or Done button, or a read-only mark.
pub fn heading(theme: &Theme, state: &State, pane: usize, note: &LoadedNote) -> El {
    let editing = state.editing_now(pane);
    let title = text(crate::i18n::t(crate::i18n::Msg::Properties))
        .font(theme.property_heading())
        .color(theme.text_normal);
    let action = {
        use crate::notes_ops::localized;
        text(if editing {
            localized("Done", "Listo")
        } else {
            localized("Edit", "Editar")
        })
        .key(pane_key(pane, "properties-edit"))
        .role("button")
        .label(if editing {
            localized(
                "Finish editing properties",
                "Terminar de editar propiedades",
            )
        } else {
            localized("Edit properties", "Editar propiedades")
        })
        .focusable(true)
        .press_on_return()
        .font(theme.ui(500.0))
        .color(if editing {
            theme.accent
        } else {
            theme.text_muted
        })
        .fill(if editing {
            theme.accent_soft
        } else {
            rune::Color::TRANSPARENT
        })
        .px(8.0)
        .py(2.0)
        .radius(crate::theme::CONTROL_RADIUS)
        .hover_fill(if editing {
            theme.accent.alpha(0.22)
        } else {
            theme.item_hover
        })
        .press_scale(0.96)
        .on_press_tx(move |state: &mut State, _: &mut Tx| {
            if state.editing_now(pane) {
                state.end_editing();
            } else {
                state.begin_editing(pane);
            }
        })
    };
    let _ = note;
    row()
        .w_full()
        .items_center()
        .pb(6.0)
        .mb(6.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .child(title)
        .child(spacer())
        .child(action)
}

fn read_only_heading(theme: &Theme) -> El {
    row()
        .w_full()
        .items_center()
        .child(
            text(crate::i18n::t(crate::i18n::Msg::Properties))
                .font(theme.property_heading())
                .color(theme.text_normal),
        )
        .child(spacer())
        .child(
            text(crate::notes_ops::localized("Read-only", "Solo lectura"))
                .font(theme.ui(400.0))
                .color(theme.text_faint),
        )
}

/// A frontmatter block that does not parse: its text, shown as written and never rewritten.
pub fn unparseable(theme: &Theme, pane: usize, note: &LoadedNote) -> El {
    let raw = note
        .document
        .frontmatter
        .clone()
        .and_then(|span| note.source.get(span))
        .unwrap_or_default()
        .trim_end();
    col()
        .key(pane_key(pane, "properties"))
        .w_full()
        .mb(20.0)
        .gap(6.0)
        .child(read_only_heading(theme))
        .child(
            text(crate::notes_ops::localized(
                "This properties block is not valid YAML, so it cannot be edited here.",
                "Este bloque de propiedades no es YAML válido, así que no se puede editar aquí.",
            ))
            .font(theme.ui(400.0))
            .color(theme.warning)
            .w_full()
            .wrap(),
        )
        .child(
            text(raw)
                .key(pane_key(pane, "properties-raw"))
                .font(theme.mono_at(12.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        )
}

/// What the note's properties look like in a pane: the editor, the read-only raw block, the
/// reading view's list, or nothing for a note without properties.
pub fn block(
    theme: &Theme,
    state: &State,
    pane: usize,
    note: &LoadedNote,
    links: &LinkSeq,
) -> Option<El> {
    if state.editing_now(pane) {
        Some(editor(theme, state, pane, note))
    } else if shows_block(note) {
        Some(unparseable(theme, pane, note))
    } else if !note.document.properties.is_empty() {
        Some(crate::reading::properties(theme, state, pane, note, links))
    } else {
        None
    }
}

pub fn shows_block(note: &LoadedNote) -> bool {
    note.document.frontmatter.is_some() && !can_edit_properties(&note.source)
}

/// The editable panel for the pane being edited.
pub fn editor(theme: &Theme, state: &State, pane: usize, note: &LoadedNote) -> El {
    let mut block = col()
        .key(pane_key(pane, "properties"))
        .w_full()
        .mb(20.0)
        .on_key(move |state: &mut State, event: &KeyEvent, _: &mut Tx| {
            if event.key == Key::Escape && state.editing_now(pane) {
                state.end_editing();
                return true;
            }
            false
        })
        .child(heading(theme, state, pane, note));
    for (index, draft) in state.props.drafts.iter().enumerate() {
        block = block.child(draft_row(theme, state, pane, index, draft));
        if state.props.menu == Some(index) {
            block = block.child(kind_menu(theme, pane, index, draft.kind));
        }
    }
    block.child(
        add_button(theme, pane_key(pane, "properties-add"), t(Msg::AddProperty))
            .on_press_tx(move |state: &mut State, tx: &mut Tx| state.add_row(pane, tx)),
    )
}

/// A quiet text action under a list: "+ Add property", "+ Add item".
pub(crate) fn add_button(theme: &Theme, key: String, label: &str) -> El {
    text(label.to_owned())
        .key(key)
        .role("button")
        .label(label.trim_start_matches('+').trim().to_owned())
        .focusable(true)
        .press_on_return()
        .font(theme.ui(400.0))
        .color(theme.text_muted)
        .px(4.0)
        .py(4.0)
        .radius(crate::theme::CONTROL_RADIUS)
        .hover_fill(theme.item_hover)
}

fn draft_row(theme: &Theme, state: &State, pane: usize, index: usize, draft: &Draft) -> El {
    let glyph = match draft.kind {
        PropertyKind::Text => &icons::PROP_TEXT,
        PropertyKind::List => &icons::PROP_LIST,
        PropertyKind::Number => &icons::PROP_NUMBER,
        PropertyKind::Date => &icons::CALENDAR,
        PropertyKind::Checkbox => &icons::PROP_BOOL,
    };
    let kind_button = el()
        .key(row_key(pane, index, "kind"))
        .role("button")
        .label(fill(Msg::PropertyTypeNamed, draft.kind.label()))
        .expanded(state.props.menu == Some(index))
        .focusable(true)
        .press_on_return()
        .w(24.0)
        .h(24.0)
        .center()
        .radius(4.0)
        .hover_fill(theme.item_hover)
        .on_press(move |state: &mut State| {
            state.props.menu = (state.props.menu != Some(index)).then_some(index);
        })
        .child(icon(glyph, 15.0).color(theme.text_faint));

    let name = field(
        theme,
        &draft.name,
        row_key(pane, index, "name"),
        t(Msg::PropertyName),
        move |state: &mut State| &mut state.props.drafts[index].name,
        move |state: &mut State, tx: &mut Tx| state.commit_name(pane, index, tx),
    )
    .w(crate::theme::property_key_width(state.pane_width(pane)))
    .placeholder(t(Msg::PropertyNamePlaceholder), theme.text_faint);
    let name = if draft.key.is_empty() {
        name.autofocus()
    } else {
        name
    };

    let value = match draft.kind {
        PropertyKind::Checkbox => checkbox(theme, pane, index, draft),
        PropertyKind::List if !draft.locked && !draft.key.is_empty() => {
            list_items(theme, pane, index, draft)
        }
        _ if draft.locked => text(draft.value.text.clone())
            .font(theme.ui(400.0))
            .color(theme.text_faint)
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
        kind => field(
            theme,
            &draft.value,
            row_key(pane, index, "value"),
            t(Msg::PropertyValue),
            move |state: &mut State| &mut state.props.drafts[index].value,
            move |state: &mut State, tx: &mut Tx| state.commit_value(pane, index, tx),
        )
        .placeholder(
            match kind {
                PropertyKind::Date => "YYYY-MM-DD",
                PropertyKind::List => "a, b, c",
                _ => t(Msg::Empty),
            },
            theme.text_faint,
        )
        .grow(1.0)
        .min_w(0.0),
    };

    // Removing the whole property reads as a delete (a bin that warms to danger), apart from
    // the small crosses that drop one list item.
    let remove = el()
        .key(row_key(pane, index, "remove"))
        .role("button")
        .label(fill(Msg::RemovePropertyNamed, &draft.name.text))
        .help(t(Msg::RemoveProperty))
        .focusable(true)
        .press_on_return()
        .hover_group_pointer()
        .size(24.0, 24.0)
        .mt(1.0)
        .center()
        .radius(4.0)
        .hover_fill(theme.danger.alpha(0.12))
        .on_press_tx(move |state: &mut State, tx: &mut Tx| state.remove_row(pane, index, tx))
        .child(
            icon(&icons::TRASH, 14.0)
                .color(theme.text_faint)
                .group_color(theme.danger),
        );

    // Rows align to their first line, so a list's name and bin sit beside its first item.
    row()
        .key(format!("pane:{pane}:property-{index}"))
        .w_full()
        .items_start()
        .gap(8.0)
        .py(3.0)
        .child(kind_button)
        .child(name)
        .child(el().grow(1.0).min_w(0.0).child(value))
        .child(remove)
}

fn list_items(theme: &Theme, pane: usize, index: usize, draft: &Draft) -> El {
    let mut list = col().w_full().gap(4.0);
    for (item, entry) in draft.items.iter().enumerate() {
        let input = field(
            theme,
            &entry.edit,
            row_key(pane, index, &format!("item-{item}")),
            t(Msg::ListItem),
            move |state: &mut State| &mut state.props.drafts[index].items[item].edit,
            move |state: &mut State, tx: &mut Tx| state.commit_item(pane, index, item, false, tx),
        )
        .placeholder(t(Msg::ListItemPlaceholder), theme.text_faint)
        .grow(1.0)
        .min_w(0.0);
        let remove = el()
            .key(row_key(pane, index, &format!("item-{item}-remove")))
            .role("button")
            .label(t(Msg::RemoveItem))
            .help(t(Msg::RemoveItem))
            .focusable(true)
            .press_on_return()
            .size(22.0, 22.0)
            .center()
            .radius(4.0)
            .hover_fill(theme.item_hover)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                state.commit_item(pane, index, item, true, tx)
            })
            .child(icon(&icons::CLOSE, 12.0).color(theme.text_faint));
        list = list.child(
            row()
                .w_full()
                .items_center()
                .gap(4.0)
                .child(input)
                .child(remove),
        );
    }
    list.child(
        add_button(theme, row_key(pane, index, "item-add"), t(Msg::AddItem))
            .on_press_tx(move |state: &mut State, tx: &mut Tx| state.add_item(pane, index, tx)),
    )
}

fn field(
    theme: &Theme,
    edit: &TextEdit,
    key: String,
    label: &str,
    on_edit: impl Fn(&mut State) -> &mut TextEdit + 'static,
    commit: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let commit = std::rc::Rc::new(commit);
    let on_submit = std::rc::Rc::clone(&commit);
    text_input(edit, theme.ui(400.0))
        .key(key)
        .label(label)
        .single_line()
        .h(26.0)
        .px(6.0)
        .py(2.0)
        .radius(4.0)
        .fill(theme.input_bg)
        .border(1.0, theme.border)
        .hover_border(theme.text_faint)
        .focus_border(theme.text_faint)
        .color(theme.text_normal)
        .caret(theme.accent, theme.accent.alpha(0.24))
        .on_edit(on_edit)
        .on_submit(move |state: &mut State, tx: &mut Tx| on_submit(state, tx))
        .on_focus_change(move |state: &mut State, focused: bool, tx: &mut Tx| {
            if !focused {
                commit(state, tx);
            }
        })
}

fn checkbox(theme: &Theme, pane: usize, index: usize, draft: &Draft) -> El {
    let on = matches!(draft.current, PropertyValue::Bool(true));
    let key = draft.key.clone();
    el().key(row_key(pane, index, "value"))
        .role("checkbox")
        .label(t(Msg::PropertyValue))
        .checked(on)
        .focusable(true)
        .press_on_return()
        .size(16.0, 16.0)
        .radius(3.0)
        .center()
        .fill(if on { theme.accent } else { Color::TRANSPARENT })
        .border(1.0, if on { theme.accent } else { theme.text_faint })
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            if !key.is_empty() {
                state.enqueue(pane, Change::Set(key.clone(), PropertyValue::Bool(!on)), tx);
            }
        })
        .child(if on {
            icon(&icons::CHECK, 12.0).color(Color::WHITE)
        } else {
            el().size(12.0, 12.0)
        })
}

fn kind_menu(theme: &Theme, pane: usize, index: usize, current: PropertyKind) -> El {
    let mut menu = row()
        .key(row_key(pane, index, "kind-menu"))
        .role("listbox")
        .label(t(Msg::PropertyType))
        .gap(4.0)
        .py(2.0)
        .pl(32.0)
        .flex_wrap();
    for kind in PropertyKind::ALL {
        menu = menu.child(
            text(kind.label())
                .key(row_key(pane, index, &format!("kind-{}", kind.label())))
                .role("option")
                .checked(kind == current)
                .focusable(true)
                .press_on_return()
                .font(theme.ui(400.0))
                .color(if kind == current {
                    theme.text_normal
                } else {
                    theme.text_muted
                })
                .px(8.0)
                .py(2.0)
                .radius(4.0)
                .fill(if kind == current {
                    theme.item_active
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(theme.item_hover)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.set_kind(pane, index, kind, tx)
                }),
        );
    }
    menu
}

/// Opens the panel for the headless `properties-edit` scene.
pub fn scene(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(crate::PITCH_NOTE);
    state.begin_editing(0);
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use super::*;

    fn temp_vault(note: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "margen-props-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        std::fs::remove_dir_all(&root).ok();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Note.md"), note).unwrap();
        root
    }

    fn open(root: &std::path::Path) -> Runtime<State> {
        let mut state = State::open_with(vec![root.to_path_buf()], true, true);
        state.open_sync("Note.md").unwrap();
        let mut rt = Runtime::new(state, crate::view, (1200.0, 800.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt
    }

    fn click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
    }

    fn type_text(rt: &mut Runtime<State>, text: &str) {
        for character in text.chars() {
            rt.key(KeyEvent {
                key: Key::Text(character.to_string()),
                mods: Mods::default(),
            });
        }
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.0);
    }

    #[test]
    fn checkbox_and_remove_write_the_file_and_refresh_the_tab() {
        let note = "---\ndone: false\nold: x\n---\n# Body\n";
        let root = temp_vault(note);
        let mut rt = open(&root);
        click(&mut rt, "pane:0:properties-edit");
        click(&mut rt, "pane:0:prop-0:value");
        let disk = std::fs::read_to_string(root.join("Note.md")).unwrap();
        assert_eq!(disk, "---\ndone: true\nold: x\n---\n# Body\n");
        assert_eq!(
            rt.state.active_note().unwrap().document.property("done"),
            Some(&PropertyValue::Bool(true))
        );
        click(&mut rt, "pane:0:prop-1:remove");
        let disk = std::fs::read_to_string(root.join("Note.md")).unwrap();
        assert_eq!(disk, "---\ndone: true\n---\n# Body\n");
        assert_eq!(rt.state.props.drafts.len(), 1);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn adding_a_property_types_a_name_and_a_value() {
        let note = "# Body\n";
        let root = temp_vault(note);
        let mut rt = open(&root);
        // A note without properties has no panel; the "Add file property" command opens it.
        rt.state.begin_editing(0);
        rt.frame(0.0);
        click(&mut rt, "pane:0:properties-add");
        type_text(&mut rt, "mood");
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        click(&mut rt, "pane:0:prop-0:value");
        type_text(&mut rt, "calm");
        let disk = std::fs::read_to_string(root.join("Note.md")).unwrap();
        assert_eq!(disk, "---\nmood: calm\n---\n# Body\n");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn an_unparseable_block_is_read_only_and_untouched() {
        let note = "---\ntitle: [oops\n---\nBody\n";
        let root = temp_vault(note);
        let mut rt = open(&root);
        assert!(rt.find("pane:0:properties-raw").is_some());
        assert!(rt.find("pane:0:properties-edit").is_none());
        rt.state.begin_editing(0);
        assert!(!rt.state.props.editing(0));
        assert_eq!(std::fs::read_to_string(root.join("Note.md")).unwrap(), note);
        std::fs::remove_dir_all(&root).ok();
    }

    fn read(root: &std::path::Path, name: &str) -> String {
        std::fs::read_to_string(root.join(name)).unwrap()
    }

    fn add_note(root: &std::path::Path, name: &str, note: &str) {
        std::fs::write(root.join(name), note).unwrap();
    }

    #[test]
    fn adding_an_existing_name_keeps_its_value() {
        let note = "---\nmood: calm\n---\n# Body\n";
        let root = temp_vault(note);
        let mut rt = open(&root);
        click(&mut rt, "pane:0:properties-edit");
        click(&mut rt, "pane:0:properties-add");
        type_text(&mut rt, "mood");
        assert_eq!(read(&root, "Note.md"), note);
        assert_eq!(rt.state.props.drafts.len(), 1);
        assert!(rt.state.notice.is_some());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn switching_the_pane_to_another_note_drops_the_drafts() {
        let root = temp_vault("---\nmood: calm\n---\n# A\n");
        add_note(&root, "Other.md", "# B\n");
        let mut rt = open(&root);
        click(&mut rt, "pane:0:properties-edit");
        click(&mut rt, "pane:0:properties-add");
        rt.state.open_sync("Other.md").unwrap();
        rt.frame(0.0);
        assert!(!rt.state.props.editing(0));
        assert!(rt.state.props.drafts.is_empty());
        // A late commit from the old draft row cannot reach the new note.
        rt.state.commit_name(0, 0, &mut Tx::default());
        assert_eq!(read(&root, "Other.md"), "# B\n");
        assert_eq!(read(&root, "Note.md"), "---\nmood: calm\n---\n# A\n");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn an_external_change_mid_edit_is_a_conflict_and_keeps_the_buffer() {
        let root = temp_vault("---\ndone: false\n---\n# Body\n");
        let mut rt = open(&root);
        click(&mut rt, "pane:0:properties-edit");
        add_note(&root, "Note.md", "---\ndone: false\n---\nChanged outside\n");
        click(&mut rt, "pane:0:prop-0:value");
        assert_eq!(
            read(&root, "Note.md"),
            "---\ndone: false\n---\nChanged outside\n"
        );
        assert!(rt.state.panes[0].tabs[0].editor.conflict);
        assert!(
            rt.state.panes[0].tabs[0]
                .editor
                .source()
                .contains("done: true")
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn two_panes_on_one_note_follow_each_other() {
        let root = temp_vault("---\ndone: false\n---\n# Body\n");
        let mut rt = open(&root);
        rt.state.split_with_note("Note.md").unwrap();
        rt.frame(0.0);
        rt.state.begin_editing(1);
        rt.frame(0.0);
        click(&mut rt, "pane:1:prop-0:value");
        assert_eq!(read(&root, "Note.md"), "---\ndone: true\n---\n# Body\n");
        assert_eq!(
            rt.state.pane_note(0).unwrap().document.property("done"),
            Some(&PropertyValue::Bool(true))
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_removed_property_with_an_open_draft_is_not_recreated() {
        let root = temp_vault("---\ndone: false\nold: x\n---\n# Body\n");
        let mut rt = open(&root);
        click(&mut rt, "pane:0:properties-edit");
        // The row is removed through another route; its stale draft then commits.
        rt.state
            .enqueue(0, Change::Remove("old".into()), &mut Tx::default());
        rt.state
            .props
            .drafts
            .push(draft("old", &PropertyValue::Text("x".into())));
        rt.state.enqueue(
            0,
            Change::Set("old".into(), PropertyValue::Text("y".into())),
            &mut Tx::default(),
        );
        assert!(!read(&root, "Note.md").contains("old"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn editing_one_list_item_leaves_the_others_untouched() {
        let note = "---\nrefs:\n  - '[[City, NY]]'\n  - \"\"\n  - ' pad '\n  - \"a\\nb\"\n  - old\n---\n# Body\n";
        let root = temp_vault(note);
        let mut rt = open(&root);
        click(&mut rt, "pane:0:properties-edit");
        let field = rt.state.props.drafts[0].items.len() - 1;
        rt.state.props.drafts[0].items[field]
            .edit
            .replace_text("new");
        rt.state.commit_item(0, 0, field, false, &mut Tx::default());
        assert_eq!(read(&root, "Note.md"), note.replace("- old", "- new"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_first_property_on_a_bom_note_keeps_one_bom_through_save_and_reload() {
        let root = temp_vault("\u{feff}# Body\n");
        let mut rt = open(&root);
        rt.state.begin_editing(0);
        rt.frame(0.0);
        click(&mut rt, "pane:0:properties-add");
        type_text(&mut rt, "mood");
        let disk = read(&root, "Note.md");
        assert_eq!(disk, "\u{feff}---\nmood:\n---\n# Body\n");
        rt.state.open_sync("Note.md").unwrap();
        assert_eq!(rt.state.pane_note(0).unwrap().source, disk);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn editing_bom_frontmatter_keeps_a_bom_at_the_start_of_the_body() {
        let note = "\u{feff}---\na: old\n---\n\u{feff}Body\n";
        let root = temp_vault(note);
        let mut rt = open(&root);
        rt.state.begin_editing(0);
        rt.frame(0.0);
        rt.state.enqueue(
            0,
            Change::Set("a".into(), PropertyValue::Text("new".into())),
            &mut Tx::default(),
        );
        rt.frame(0.5);
        assert_eq!(
            read(&root, "Note.md"),
            "\u{feff}---\na: new\n---\n\u{feff}Body\n"
        );
        std::fs::remove_dir_all(&root).ok();
    }
}
