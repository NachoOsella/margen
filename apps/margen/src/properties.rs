//! Editing frontmatter properties from the reading view.
//!
//! The Markdown file stays the source of truth. Each change is one operation (set, remove,
//! rename) that `core_markdown` applies to the text on disk, so only the touched lines change and
//! the body is preserved. The read, the edit and the guarded write (`replace_if`) run on a task
//! thread; the result swaps the note into every tab that shows it and refreshes the index.
//!
//! A frontmatter block that does not parse as a mapping is shown read-only and never rewritten.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use core_markdown::{
    EditError, PropertyKind, PropertyValue, can_edit_properties, convert_property, parse,
    remove_property, rename_property, set_property, value_from_text,
};
use core_vault::{LocalFs, ReplaceOutcome, Storage, VaultPath};
use rune::task;
use rune::{
    Color, El, Key, KeyEvent, TextEdit, Tx, Waker, col, el, icon, row, spacer, text, text_input,
};

use crate::commands::Command;
use crate::icons;
use crate::theme::{self, Theme};
use crate::vault::{self, LoadedNote};
use crate::{State, pane_key};

#[derive(Clone)]
enum Change {
    Set(String, PropertyValue),
    Remove(String),
    Rename(String, String),
}

struct Job {
    path: String,
    change: Change,
}

struct Done {
    path: String,
    result: Result<String, String>,
}

struct Draft {
    /// The property's name in the file, empty for a row that was just added.
    key: String,
    name: TextEdit,
    value: TextEdit,
    kind: PropertyKind,
    current: PropertyValue,
    /// What the name and value fields held when last committed or loaded.
    committed_name: String,
    committed_value: String,
    /// Nested YAML the model flattens to text: shown, never rewritten from the text field.
    locked: bool,
}

#[derive(Default)]
pub struct PropsUi {
    /// The pane whose properties are being edited.
    editing: Option<usize>,
    drafts: Vec<Draft>,
    /// The row whose type menu is open.
    menu: Option<usize>,
    queue: VecDeque<Job>,
    busy: bool,
    done: Arc<Mutex<Vec<Done>>>,
    waker: Option<Waker>,
}

impl PropsUi {
    pub fn set_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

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
            if state.pane_note(pane).is_none() {
                return;
            }
            state.begin_editing(pane);
            if state.props.editing == Some(pane) {
                state.add_row(pane, tx);
            }
        },
    )]
}

impl State {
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

    fn end_editing(&mut self) {
        self.props.editing = None;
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
        self.props.menu = None;
    }

    fn add_row(&mut self, pane: usize, tx: &mut Tx) {
        if self.props.editing != Some(pane) || self.props.drafts.iter().any(|d| d.key.is_empty()) {
            return;
        }
        self.props.drafts.push(draft("", &PropertyValue::Empty));
        tx.focus(row_key(pane, self.props.drafts.len() - 1, "name"), true);
    }

    fn enqueue(&mut self, pane: usize, change: Change) {
        let Some(path) = self.pane_note(pane).map(|note| note.path.clone()) else {
            return;
        };
        self.props.queue.push_back(Job { path, change });
        self.pump();
    }

    fn pump(&mut self) {
        if self.props.busy {
            return;
        }
        let Some(job) = self.props.queue.pop_front() else {
            return;
        };
        if !self.persist {
            self.props.queue.clear();
            self.notice = Some("Properties are not saved in a read-only run".to_owned());
            return;
        }
        self.props.busy = true;
        let root = self.root.clone();
        if self.sync {
            let result = write_change(&root, &job);
            self.finish(Done {
                path: job.path,
                result,
            });
            return;
        }
        let done = Arc::clone(&self.props.done);
        let waker = self.props.waker.clone();
        let path = job.path.clone();
        let spawned = task::spawn("margen-properties", move || {
            let result = write_change(&root, &job);
            done.lock().unwrap().push(Done {
                path: job.path,
                result,
            });
            if let Some(waker) = waker {
                waker();
            }
        });
        if let Err(error) = spawned {
            self.finish(Done {
                path,
                result: Err(error.to_string()),
            });
        }
    }

    /// Swaps the written note into every tab that shows it and refreshes the index.
    fn finish(&mut self, done: Done) {
        self.props.busy = false;
        match done.result {
            Ok(source) => {
                for pane in &mut self.panes {
                    for tab in &mut pane.tabs {
                        if tab.note.as_ref().is_some_and(|note| note.path == done.path) {
                            tab.note = Some(LoadedNote {
                                path: done.path.clone(),
                                document: parse(&source),
                                source: source.clone(),
                            });
                        }
                    }
                }
                if let Ok(path) = VaultPath::new(&done.path) {
                    self.index.upsert(path, &source);
                }
                self.revision += 1;
                self.rebuild_drafts();
            }
            Err(error) => {
                self.props.queue.clear();
                self.notice = Some(error);
                self.rebuild_drafts();
            }
        }
        self.pump();
    }

    fn commit_name(&mut self, pane: usize, index: usize) {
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
            Change::Set(name, PropertyValue::Empty)
        } else if name.is_empty() {
            draft.name.replace_text(draft.key.clone());
            draft.committed_name = draft.key.clone();
            self.notice = Some("A property needs a name".to_owned());
            return;
        } else {
            Change::Rename(draft.key.clone(), name)
        };
        self.enqueue(pane, change);
    }

    fn commit_value(&mut self, pane: usize, index: usize) {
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
                self.enqueue(pane, Change::Set(key, value));
            }
            Err(error) => self.notice = Some(error.to_string()),
        }
    }

    fn set_kind(&mut self, pane: usize, index: usize, kind: PropertyKind) {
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
        self.enqueue(pane, Change::Set(key, value));
    }

    fn remove_row(&mut self, pane: usize, index: usize) {
        let Some(draft) = self.props.drafts.get(index) else {
            return;
        };
        if draft.key.is_empty() {
            self.props.drafts.remove(index);
            return;
        }
        let key = draft.key.clone();
        self.enqueue(pane, Change::Remove(key));
    }
}

fn draft(key: &str, value: &PropertyValue) -> Draft {
    let mut name = TextEdit::default();
    name.replace_text(key);
    let mut field = TextEdit::default();
    let value_text = value.text();
    field.replace_text(value_text.clone());
    Draft {
        key: key.to_owned(),
        name,
        value: field,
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

fn write_change(root: &std::path::Path, job: &Job) -> Result<String, String> {
    let fs = LocalFs::open(root).map_err(|error| error.to_string())?;
    let path = VaultPath::new(&job.path).map_err(|error| error.to_string())?;
    let original = vault::block_on(fs.read_to_string(&path)).map_err(|error| error.to_string())?;
    let edited = match &job.change {
        Change::Set(key, value) => set_property(&original, key, value),
        Change::Remove(key) => remove_property(&original, key),
        Change::Rename(old, new) => rename_property(&original, old, new),
    }
    .map_err(|error| error.to_string())?;
    if edited == original {
        return Ok(original);
    }
    match vault::block_on(fs.replace_if(&path, original.as_bytes(), edited.as_bytes())) {
        Ok(ReplaceOutcome::Replaced) => Ok(edited),
        Ok(ReplaceOutcome::Changed) => {
            Err("The note changed on disk, so the property was not saved".to_owned())
        }
        Err(error) => Err(error.to_string()),
    }
}

/// Applies finished writes. Called from `poll`; returns whether anything changed.
pub fn drain(state: &mut State) -> bool {
    let finished = std::mem::take(&mut *state.props.done.lock().unwrap());
    let changed = !finished.is_empty();
    for done in finished {
        state.finish(done);
    }
    changed
}

fn row_key(pane: usize, index: usize, part: &str) -> String {
    pane_key(pane, &format!("prop-{index}:{part}"))
}

/// The heading row: the title and the Edit or Done button, or a read-only mark.
pub fn heading(theme: &Theme, state: &State, pane: usize, note: &LoadedNote) -> El {
    let editing = state.props.editing(pane);
    let title = text(crate::i18n::t(crate::i18n::Msg::Properties))
        .font(theme::property_heading())
        .color(theme.text_normal);
    let action = if editing || can_edit_properties(&note.source) {
        text(if editing { "Done" } else { "Edit" })
            .key(pane_key(pane, "properties-edit"))
            .role("button")
            .label(if editing {
                "Finish editing properties"
            } else {
                "Edit properties"
            })
            .focusable(true)
            .press_on_return()
            .font(theme.ui(400.0))
            .color(theme.text_muted)
            .px(6.0)
            .py(2.0)
            .radius(4.0)
            .hover_fill(theme.item_hover)
            .on_press_tx(move |state: &mut State, _: &mut Tx| {
                if state.props.editing(pane) {
                    state.end_editing();
                } else {
                    state.begin_editing(pane);
                }
            })
    } else {
        text("Read-only")
            .font(theme.ui(400.0))
            .color(theme.text_faint)
    };
    row()
        .w_full()
        .items_center()
        .mb(4.0)
        .child(title)
        .child(spacer())
        .child(action)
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
        .child(heading(theme, &State::failed(String::new()), pane, note))
        .child(
            text("This properties block is not valid YAML, so it cannot be edited here.")
                .font(theme.ui(400.0))
                .color(theme.warning)
                .w_full()
                .wrap(),
        )
        .child(
            text(raw)
                .key(pane_key(pane, "properties-raw"))
                .font(theme::mono(12.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        )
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
            if event.key == Key::Escape && state.props.editing(pane) {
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
        text("+ Add property")
            .key(pane_key(pane, "properties-add"))
            .role("button")
            .focusable(true)
            .press_on_return()
            .font(theme.ui(400.0))
            .color(theme.text_faint)
            .py(6.0)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| state.add_row(pane, tx)),
    )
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
        .label(format!("Property type: {}", draft.kind.label()))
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
        "Property name",
        move |state: &mut State| &mut state.props.drafts[index].name,
        move |state: &mut State| state.commit_name(pane, index),
    )
    .w(150.0)
    .placeholder("Name", theme.text_faint);
    let name = if draft.key.is_empty() {
        name.autofocus()
    } else {
        name
    };

    let value = match draft.kind {
        PropertyKind::Checkbox => checkbox(theme, pane, index, draft),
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
            "Property value",
            move |state: &mut State| &mut state.props.drafts[index].value,
            move |state: &mut State| state.commit_value(pane, index),
        )
        .placeholder(
            match kind {
                PropertyKind::Date => "YYYY-MM-DD",
                PropertyKind::List => "a, b, c",
                _ => "Empty",
            },
            theme.text_faint,
        )
        .grow(1.0)
        .min_w(0.0),
    };

    let remove = el()
        .key(row_key(pane, index, "remove"))
        .role("button")
        .label("Remove property")
        .focusable(true)
        .press_on_return()
        .size(24.0, 24.0)
        .center()
        .radius(4.0)
        .hover_fill(theme.item_hover)
        .on_press(move |state: &mut State| {
            state.remove_row(pane, index);
        })
        .child(icon(&icons::CLOSE, 14.0).color(theme.text_faint));

    row()
        .key(format!("pane:{pane}:property-{index}"))
        .w_full()
        .items_center()
        .gap(8.0)
        .py(3.0)
        .child(kind_button)
        .child(name)
        .child(el().grow(1.0).min_w(0.0).child(value))
        .child(remove)
}

fn field(
    theme: &Theme,
    edit: &TextEdit,
    key: String,
    label: &str,
    on_edit: impl Fn(&mut State) -> &mut TextEdit + 'static,
    commit: impl Fn(&mut State) + 'static,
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
        .fill(theme.code_bg)
        .border(1.0, theme.border)
        .color(theme.text_normal)
        .caret(theme.accent, theme.accent.alpha(0.24))
        .on_edit(on_edit)
        .on_submit(move |state: &mut State, _: &mut Tx| on_submit(state))
        .on_focus_change(move |state: &mut State, focused: bool, _: &mut Tx| {
            if !focused {
                commit(state);
            }
        })
}

fn checkbox(theme: &Theme, pane: usize, index: usize, draft: &Draft) -> El {
    let on = matches!(draft.current, PropertyValue::Bool(true));
    let key = draft.key.clone();
    el().key(row_key(pane, index, "value"))
        .role("checkbox")
        .label("Property value")
        .checked(on)
        .focusable(true)
        .press_on_return()
        .size(16.0, 16.0)
        .radius(3.0)
        .center()
        .fill(if on { theme.accent } else { Color::TRANSPARENT })
        .border(1.0, if on { theme.accent } else { theme.text_faint })
        .on_press(move |state: &mut State| {
            if !key.is_empty() {
                state.enqueue(pane, Change::Set(key.clone(), PropertyValue::Bool(!on)));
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
        .label("Property type")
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
                .on_press(move |state: &mut State| state.set_kind(pane, index, kind)),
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
        let root = std::env::temp_dir().join(format!(
            "margen-props-{}-{}",
            std::process::id(),
            note.len()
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
}
