//! Pick a Markdown template and insert it as an editor edit.

use core_vault::VaultPath;
use rune::{El, ScrollSpec, TextEdit, Tx, col, row, text, text_input};

use crate::commands::Command;
use crate::editor_view::Mode;
use crate::notes_ops::{LibraryJob, library_dialog, localized, now_timestamp};
use crate::theme::{self, Theme};
use crate::{State, pane_key, pane_viewport};

#[derive(Default)]
pub struct Picker {
    session: u64,
    dialog: Option<Dialog>,
}

impl Picker {
    pub fn is_open(&self) -> bool {
        self.dialog.is_some()
    }
}

struct Dialog {
    filter: TextEdit,
    paths: Option<Vec<VaultPath>>,
    target: (u64, String),
    rendering: bool,
    error: Option<String>,
}

impl Dialog {
    fn filtered(&self) -> impl Iterator<Item = &VaultPath> {
        let query = self.filter.text.trim().to_lowercase();
        self.paths
            .iter()
            .flatten()
            .filter(move |path| path.as_str().to_lowercase().contains(&query))
    }
}

pub(crate) fn label() -> &'static str {
    localized("Insert template", "Insertar plantilla")
}

pub fn commands() -> Vec<Command> {
    vec![
        Command::new("templates:insert", label(), open)
            .when(|state| state.active_editor_tab_id().is_some()),
    ]
}

fn open(state: &mut State, tx: &mut Tx) {
    let (Some(id), Some(path)) = (state.active_editor_tab_id(), state.active_path()) else {
        return;
    };
    let target = (id, path.to_owned());
    state.template_picker.session += 1;
    let daily_template = state.settings.config.daily_notes.template.clone();
    let submitted = state.request_library(LibraryJob::ListTemplates {
        session: state.template_picker.session,
        daily_template,
    });
    state.template_picker.dialog = Some(Dialog {
        filter: TextEdit::default(),
        paths: None,
        target,
        rendering: false,
        error: (!submitted).then(|| {
            localized(
                "Templates are unavailable",
                "Las plantillas no están disponibles",
            )
            .to_owned()
        }),
    });
    tx.focus_when_shown("templates:filter", true);
}

fn close(state: &mut State, tx: &mut Tx) {
    state.template_picker.dialog = None;
    let pane = state.active_pane;
    let key = if state.active_mode() == Mode::Live && state.active_editor_tab_id().is_some() {
        pane_key(pane, "editor")
    } else {
        pane_viewport(pane)
    };
    tx.focus_when_shown(key, true);
}

fn first_match(state: &mut State, _: &mut Tx) {
    let path = state
        .template_picker
        .dialog
        .as_ref()
        .and_then(|dialog| dialog.filtered().next().cloned());
    if let Some(path) = path {
        render(state, path);
    }
}

fn render(state: &mut State, template: VaultPath) {
    let Some(dialog) = state.template_picker.dialog.as_ref() else {
        return;
    };
    if dialog.rendering {
        return;
    }
    let title = crate::vault::display_name(&dialog.target.1, false);
    let submitted = state.request_library(LibraryJob::RenderTemplate {
        session: state.template_picker.session,
        template,
        title,
        now: now_timestamp(),
    });
    if let Some(dialog) = &mut state.template_picker.dialog {
        dialog.rendering = submitted;
        dialog.error = (!submitted).then(|| {
            localized(
                "Templates are unavailable",
                "Las plantillas no están disponibles",
            )
            .to_owned()
        });
    }
}

pub(crate) fn listed(state: &mut State, session: u64, result: Result<Vec<VaultPath>, String>) {
    if session == state.template_picker.session
        && let Some(dialog) = &mut state.template_picker.dialog
    {
        match result {
            Ok(paths) => dialog.paths = Some(paths),
            Err(error) => {
                dialog.error = Some(format!(
                    "{}: {error}",
                    localized(
                        "Could not list templates",
                        "No se pudieron listar las plantillas"
                    )
                ))
            }
        }
    }
}

pub(crate) fn rendered(
    state: &mut State,
    session: u64,
    result: Result<String, String>,
    tx: &mut Tx,
) {
    if session != state.template_picker.session {
        return;
    }
    let Some(dialog) = &mut state.template_picker.dialog else {
        return;
    };
    dialog.rendering = false;
    let markdown = match result {
        Ok(markdown) => markdown,
        Err(error) => {
            dialog.error = Some(format!(
                "{}: {error}",
                localized(
                    "Could not read the template",
                    "No se pudo leer la plantilla"
                )
            ));
            return;
        }
    };
    let (id, path) = dialog.target.clone();
    if state.active_editor_tab_id() != Some(id) || state.active_path() != Some(path.as_str()) {
        close(state, tx);
        state.notice = Some(
            localized(
                "The target note changed. The template was not inserted.",
                "La nota de destino cambió. No se insertó la plantilla.",
            )
            .to_owned(),
        );
        return;
    }
    state.set_editor_mode(state.active_pane, Mode::Live);
    if let Some(tab) = state.tab_with_id_mut(id) {
        tab.editor.text.insert(&markdown);
        state.editor_changed(id, tx);
    }
    close(state, tx);
}

pub fn view(theme: &Theme, state: &State) -> Option<El> {
    let dialog = state.template_picker.dialog.as_ref()?;
    let field = text_input(&dialog.filter, theme.ui(400.0))
        .key("templates:filter")
        .label(localized("Filter templates", "Filtrar plantillas"))
        .placeholder(
            localized("Filter templates", "Filtrar plantillas"),
            theme.text_faint,
        )
        .single_line()
        .h(theme::CONTROL_HEIGHT)
        .w_full()
        .px(9.0)
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.code_bg)
        .border(1.0, theme.border)
        .color(theme.text_normal)
        .caret(theme.accent, theme.accent.alpha(0.24))
        .on_edit(
            |state: &mut State| match state.template_picker.dialog.as_mut() {
                Some(dialog) => &mut dialog.filter,
                None => &mut state.scratch,
            },
        )
        .on_submit(first_match);
    let mut body = col().w_full().gap(6.0).child(field);
    let mut list = col().w_full();
    let mut filtered = dialog.filtered().peekable();
    let has_matches = filtered.peek().is_some();
    let status = if dialog.rendering {
        Some(localized("Reading template…", "Leyendo plantilla…"))
    } else if let Some(error) = &dialog.error {
        Some(error.as_str())
    } else {
        match &dialog.paths {
            None => Some(localized("Loading templates…", "Cargando plantillas…")),
            Some(paths) if paths.is_empty() => Some(localized(
                "No templates found.",
                "No se encontraron plantillas.",
            )),
            Some(_) if !has_matches => Some(localized(
                "No matching templates.",
                "Ninguna plantilla coincide.",
            )),
            Some(_) => None,
        }
    };
    if let Some(status) = status {
        body = body.child(
            text(status)
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .wrap(),
        );
    }
    for path in filtered {
        let template = path.clone();
        list = list.child(
            row()
                .key(format!("templates:item:{path}"))
                .role("button")
                .label(path.as_str())
                .focusable(true)
                .press_on_return()
                .disabled(dialog.rendering)
                .items_center()
                .w_full()
                .h(theme::CONTROL_HEIGHT)
                .px(8.0)
                .radius(theme::CONTROL_RADIUS)
                .hover_fill(theme.item_hover)
                .on_press(move |state: &mut State| render(state, template.clone()))
                .child(
                    text(path.as_str())
                        .font(theme.ui(400.0))
                        .color(theme.text_normal)
                        .truncate(),
                ),
        );
    }
    if has_matches {
        body = body.child(
            col()
                .w_full()
                .max_h(252.0)
                .scroll(ScrollSpec::default())
                .child(list),
        );
    }
    Some(library_dialog(
        theme,
        "templates:modal",
        label(),
        close,
        body,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes_ops::test_support::{TestVault, command, press, settle};
    use rune::Key;

    #[test]
    fn workspace_feature_template_filter_and_enter_insert_at_caret() {
        let vault = TestVault::new(&[
            ("Note.md", "beforeafter"),
            ("Snippets/Basic.md", "Basic"),
            ("Snippets/Meeting.md", "Meeting for {{title}}."),
        ]);
        let mut rt = vault.open("Note.md");
        rt.state.settings.config.daily_notes.template = "Snippets/Daily.md".to_owned();
        rt.state.set_editor_mode(0, Mode::Reading);
        rt.state.active_tab_mut().unwrap().editor.text.set_caret(6);

        command(&mut rt, "templates:insert");
        settle(&mut rt);
        assert!(rt.find("templates:item:Snippets/Basic.md").is_some());
        assert_eq!(rt.presented_focus_key(), Some("templates:filter"));

        press(&mut rt, Key::Text("meet".to_owned()));
        assert!(rt.find("templates:item:Snippets/Basic.md").is_none());
        assert!(rt.find("templates:item:Snippets/Meeting.md").is_some());
        press(&mut rt, Key::Enter);
        settle(&mut rt);
        assert!(rt.find("templates:modal").is_none());
        assert_eq!(rt.state.active_mode(), Mode::Live);
        assert_eq!(
            rt.state.active_editor().unwrap().body(),
            "beforeMeeting for Note.after"
        );

        rt.key(rune::KeyEvent {
            key: Key::Command('z'),
            mods: rune::Mods {
                cmd: true,
                ctrl: true,
                ..rune::Mods::default()
            },
        });
        rt.frame(0.0);
        assert_eq!(rt.state.active_editor().unwrap().body(), "beforeafter");

        rt.update(|state, _| state.settings.config.general.language = core_config::Language::Es);
        rt.frame(0.0);
        let title = rt
            .state
            .commands
            .iter()
            .find(|cmd| cmd.id == "templates:insert")
            .unwrap()
            .title();
        assert_eq!(title, "Insertar plantilla");
        command(&mut rt, "templates:insert");
        press(&mut rt, Key::Escape);
        settle(&mut rt);
        assert!(rt.find("templates:modal").is_none());
    }
}
