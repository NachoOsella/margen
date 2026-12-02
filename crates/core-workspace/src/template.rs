//! Template variables for new notes and inserted templates.

use core_vault::{Storage, VaultPath};

use crate::Timestamp;
use crate::error::Result;
use crate::workspace::Workspace;

/// Replaces the template variables Margen supports, as Obsidian does:
///
/// - `{{date}}` with the date in `YYYY-MM-DD`.
/// - `{{time}}` with the local time in `HH:mm`.
/// - `{{title}}` with `title`, the note the template lands in.
/// - `{{date:FORMAT}}` with the date formatted using [`Timestamp::format_date`] tokens.
///
/// A placeholder that is not one of these stays as written, so a template can carry other
/// `{{...}}` text. An unclosed `{{` is copied to the end.
///
/// ```
/// use core_workspace::{Timestamp, render_template};
///
/// let now = Timestamp::from_unix_seconds(0);
/// assert_eq!(
///     render_template("# {{title}} on {{date}}", "Daily", now),
///     "# Daily on 1970-01-01"
/// );
/// ```
pub fn render_template(source: &str, title: &str, now: Timestamp) -> String {
    let mut rendered = String::with_capacity(source.len() + 32);
    let mut rest = source;
    while let Some(start) = rest.find("{{") {
        rendered.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            rendered.push_str(&rest[start..]);
            return rendered;
        };
        let variable = &after[..end];
        match variable {
            "date" => rendered.push_str(&now.format_date("YYYY-MM-DD")),
            "time" => rendered.push_str(&now.format_time()),
            "title" => rendered.push_str(title),
            _ => match variable.strip_prefix("date:") {
                Some(format) => rendered.push_str(&now.format_date(format)),
                None => {
                    rendered.push_str("{{");
                    rendered.push_str(variable);
                    rendered.push_str("}}");
                }
            },
        }
        rest = &after[end + 2..];
    }
    rendered.push_str(rest);
    rendered
}

impl<S: Storage> Workspace<S> {
    /// Lists the Markdown templates directly inside `folder`, sorted by path.
    ///
    /// `None` means the vault root. A missing folder is an empty list, so the command palette
    /// opens cleanly before the first template exists. Subfolders are not templates themselves;
    /// call the method with the subfolder to list its contents.
    ///
    /// # Errors
    ///
    /// Fails when `folder` is an existing file.
    pub async fn list_templates(&self, folder: Option<&VaultPath>) -> Result<Vec<VaultPath>> {
        self.check_folder(folder)?;
        Ok(self
            .entries
            .iter()
            .filter(|(path, is_dir)| {
                !**is_dir && path.is_markdown() && path.parent() == folder.map(VaultPath::as_str)
            })
            .map(|(path, _)| path.clone())
            .collect())
    }

    /// Reads `template` and renders it for insertion into a note titled `title`.
    ///
    /// `{{date}}`, `{{time}}`, `{{title}}` and `{{date:FORMAT}}` use `now`, exactly as
    /// [`render_template`] does. The template is read before anything is written, so a missing
    /// file fails without touching the note.
    ///
    /// # Errors
    ///
    /// Fails when the template cannot be read or is not valid UTF-8.
    pub async fn render_template_file(
        &self,
        template: &VaultPath,
        title: &str,
        now: Timestamp,
    ) -> Result<String> {
        let source = self.storage.read_to_string(template).await?;
        Ok(render_template(&source, title, now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-11-29T19:50:00Z, a Sunday.
    fn now() -> Timestamp {
        Timestamp::from_unix_seconds(1_795_981_800)
    }

    #[test]
    fn replaces_the_supported_variables() {
        assert_eq!(
            render_template("{{date}} {{time}} {{title}}", "Meeting", now()),
            "2026-11-29 19:50 Meeting"
        );
        assert_eq!(
            render_template("{{date:dddd, MMMM D, YYYY}}", "Meeting", now()),
            "Sunday, November 29, 2026"
        );
    }

    #[test]
    fn replaces_every_occurrence() {
        assert_eq!(
            render_template(
                "# {{title}}\n\nCreated {{date}}.\n\nUpdated {{date}}.\n",
                "Idea",
                now()
            ),
            "# Idea\n\nCreated 2026-11-29.\n\nUpdated 2026-11-29.\n"
        );
    }

    #[test]
    fn keeps_unknown_placeholders_and_unclosed_braces() {
        assert_eq!(
            render_template("{{author}} {{date}} {{", "Note", now()),
            "{{author}} 2026-11-29 {{"
        );
        assert_eq!(render_template("", "Note", now()), "");
        assert_eq!(
            render_template("no variables", "Note", now()),
            "no variables"
        );
    }

    #[test]
    fn renders_the_local_wall_clock() {
        let local = now().with_utc_offset_seconds(3_600);
        assert_eq!(
            render_template("{{date}} {{time}}", "Note", local),
            "2026-11-29 20:50"
        );
    }
}
