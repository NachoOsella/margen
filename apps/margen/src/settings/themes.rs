//! Vault theme discovery and persistence. Only the loader and settings workers touch disk.

use std::collections::BTreeMap;
use std::path::Path;

use core_config::{Theme as Palette, load_theme, load_theme_with_base};
use core_vault::{LocalFs, ReplaceOutcome, Storage, VaultPath};

use crate::vault::block_on;

const DIRECTORY: &str = ".app/themes";

pub(crate) type Themes = BTreeMap<String, CustomTheme>;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Draft {
    pub palette: Palette,
    pub base: String,
}

pub(crate) struct CustomTheme {
    pub(super) draft: Option<Draft>,
    explicit_base: Option<String>,
    saved: [Palette; 2],
    pub source: Option<String>,
    pub pending: bool,
}

impl CustomTheme {
    pub(super) fn new(draft: Draft) -> Self {
        Self {
            saved: [draft.palette.clone(), draft.palette.clone()],
            explicit_base: Some(draft.base.clone()),
            draft: Some(draft),
            source: None,
            pending: false,
        }
    }

    pub fn palette(&self, mode_base: &str) -> &Palette {
        self.draft.as_ref().map_or_else(
            || &self.saved[usize::from(mode_base == "obsidian-light")],
            |draft| &draft.palette,
        )
    }

    pub fn base(&self, mode_base: &'static str) -> &str {
        self.draft
            .as_ref()
            .map(|draft| draft.base.as_str())
            .or(self.explicit_base.as_deref())
            .unwrap_or(mode_base)
    }

    pub(super) fn edit(&mut self, mode_base: &'static str) -> &mut Draft {
        if self.draft.is_none() {
            self.draft = Some(Draft {
                palette: self.palette(mode_base).clone(),
                base: self.base(mode_base).to_owned(),
            });
        }
        self.draft.as_mut().expect("an edit has a draft")
    }

    pub(super) fn saved(&mut self, draft: Draft, source: String) {
        if self.draft.as_ref() == Some(&draft) {
            self.draft = None;
        }
        self.saved = [draft.palette.clone(), draft.palette];
        self.explicit_base = Some(draft.base);
        self.source = Some(source);
    }
}

// Slugs are portable and cannot collide with a built-in or address another directory.
pub(super) fn valid_id(name: &str) -> bool {
    let reserved = matches!(name, "con" | "prn" | "aux" | "nul")
        || name
            .strip_prefix("com")
            .or_else(|| name.strip_prefix("lpt"))
            .is_some_and(|number| number.len() == 1 && number.as_bytes()[0].is_ascii_digit());
    !name.is_empty()
        && name.len() <= 64
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
        && !reserved
        && Palette::builtin(name).is_none()
}

fn theme_path(id: &str) -> Result<VaultPath, String> {
    if !valid_id(id) {
        return Err(format!("Invalid theme filename: {id}"));
    }
    VaultPath::new(&format!("{DIRECTORY}/{id}.toml")).map_err(|error| error.to_string())
}

pub(crate) fn discover(storage: &LocalFs) -> (Themes, Vec<String>) {
    let mut themes = Themes::new();
    let mut warnings = Vec::new();
    // LocalFs::list intentionally hides .app. Enumerate names here and read every file through
    // LocalFs, which refuses symlinks in every component, including .app and themes.
    let directory = storage.root().join(DIRECTORY);
    if [storage.root().join(".app"), directory.clone()]
        .iter()
        .all(|path| std::fs::symlink_metadata(path).is_ok_and(|entry| entry.is_dir()))
    {
        match std::fs::read_dir(directory) {
            Ok(entries) => {
                for entry in entries {
                    let Ok(entry) = entry else { continue };
                    let file = entry.file_name();
                    let Some(id) = file.to_str().and_then(|name| name.strip_suffix(".toml")) else {
                        continue;
                    };
                    let Ok(path) = theme_path(id) else { continue };
                    match read_theme(storage, &path) {
                        Ok((theme, diagnostics)) => {
                            themes.insert(id.to_owned(), theme);
                            warnings.extend(diagnostics);
                        }
                        Err(error) => warnings.push(format!("{path}: {error}")),
                    }
                }
            }
            Err(error) => warnings.push(format!("{DIRECTORY}: {error}")),
        }
    }
    (themes, warnings)
}

fn read_theme(storage: &LocalFs, path: &VaultPath) -> Result<(CustomTheme, Vec<String>), String> {
    let source = block_on(storage.read_to_string(path)).map_err(|error| error.to_string())?;
    let (dark, explicit_base) = load_theme_with_base(&source, &Palette::obsidian_dark())
        .map_err(|error| error.to_string())?;
    let light = if explicit_base.is_some() {
        dark.value.clone()
    } else {
        load_theme(&source, &Palette::obsidian_light())
            .map_err(|error| error.to_string())?
            .value
    };
    let warnings = dark
        .warnings
        .iter()
        .map(|warning| format!("{path}: {warning}"))
        .collect();
    Ok((
        CustomTheme {
            saved: [dark.value, light],
            explicit_base,
            source: Some(source),
            draft: None,
            pending: false,
        },
        warnings,
    ))
}

pub(super) fn save(
    root: &Path,
    id: &str,
    expected: Option<&str>,
    contents: &str,
) -> Result<(), String> {
    let path = theme_path(id)?;
    let storage = LocalFs::open(root).map_err(|error| error.to_string())?;
    match expected {
        Some(expected) => {
            match block_on(storage.replace_if(&path, expected.as_bytes(), contents.as_bytes())) {
                Ok(ReplaceOutcome::Replaced) => Ok(()),
                Ok(ReplaceOutcome::Changed) => Err(format!("{path} changed on disk")),
                Err(error) => Err(error.to_string()),
            }
        }
        None => block_on(storage.create_new(&path, contents.as_bytes()))
            .map_err(|error| error.to_string()),
    }
}

pub(super) fn delete(root: &Path, id: &str, expected: &str) -> Result<(), String> {
    let path = theme_path(id)?;
    let storage = LocalFs::open(root).map_err(|error| error.to_string())?;
    if block_on(storage.read_to_string(&path)).map_err(|error| error.to_string())? != expected {
        return Err(format!("{path} changed on disk"));
    }
    block_on(storage.delete(&path)).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_ids_cannot_escape_the_directory_or_shadow_a_preset() {
        for id in [
            "",
            "../x",
            "x/y",
            "x\\y",
            "/tmp",
            " x",
            "x.toml",
            "x:y",
            "con",
            "lpt2",
            "obsidian-dark",
            "gruvbox-material-dark-hard",
        ] {
            assert!(theme_path(id).is_err(), "{id}");
        }
        assert_eq!(
            theme_path("field-notes_2").unwrap().as_str(),
            ".app/themes/field-notes_2.toml"
        );
    }
}
