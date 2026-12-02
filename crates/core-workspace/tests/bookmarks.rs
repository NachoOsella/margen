//! Bookmark persistence and rename retargeting through a workspace.

mod support;

use core_workspace::{Bookmark, Bookmarks, Workspace, WorkspaceError};
use support::{MemoryStorage, block_on, path};

fn note(value: &str, title: &str) -> Bookmark {
    Bookmark::Note {
        path: path(value),
        title: title.to_owned(),
    }
}

fn folder(value: &str, title: &str) -> Bookmark {
    Bookmark::Folder {
        path: path(value),
        title: title.to_owned(),
    }
}

fn search(query: &str, title: &str) -> Bookmark {
    Bookmark::Search {
        query: query.to_owned(),
        title: title.to_owned(),
    }
}

#[test]
fn a_missing_file_loads_an_empty_list() {
    let storage = MemoryStorage::new();
    let workspace = block_on(Workspace::load(storage)).unwrap();

    assert!(block_on(workspace.load_bookmarks()).unwrap().is_empty());
}

#[test]
fn save_and_load_round_trip_every_kind() {
    let storage = MemoryStorage::new();
    let workspace = block_on(Workspace::load(storage.clone())).unwrap();
    let mut bookmarks = Bookmarks::default();
    bookmarks.add(note("Notes/One.md", "One \"quoted\""));
    bookmarks.add(folder("Notes", "Notes"));
    bookmarks.add(search("tag:idea", "Ideas"));

    block_on(workspace.save_bookmarks(&bookmarks)).unwrap();

    assert_eq!(
        storage.file(".app/bookmarks.toml"),
        Some(bookmarks.to_toml())
    );
    assert_eq!(block_on(workspace.load_bookmarks()).unwrap(), bookmarks);
}

#[test]
fn a_malformed_file_is_reported_with_its_line() {
    let storage = MemoryStorage::new().with_file(
        ".app/bookmarks.toml",
        "[[bookmark]]\nkind = \"note\"\ntitle = \"No path\"\n",
    );
    let workspace = block_on(Workspace::load(storage)).unwrap();

    let error = block_on(workspace.load_bookmarks()).unwrap_err();

    assert!(matches!(error, WorkspaceError::Bookmarks(_)));
    assert!(error.to_string().contains("line 1"));
    assert!(error.to_string().contains(".app/bookmarks.toml"));
}

#[test]
fn saving_creates_the_hidden_app_folder() {
    let storage = MemoryStorage::new();
    let workspace = block_on(Workspace::load(storage.clone())).unwrap();
    let mut bookmarks = Bookmarks::default();
    bookmarks.add(note("A.md", "A"));

    block_on(workspace.save_bookmarks(&bookmarks)).unwrap();

    assert!(storage.contains(".app/bookmarks.toml"));
}

#[test]
fn bookmarks_survive_a_vault_reload() {
    let storage = MemoryStorage::new();
    {
        let workspace = block_on(Workspace::load(storage.clone())).unwrap();
        let mut bookmarks = Bookmarks::default();
        bookmarks.add(note("A.md", "A"));
        bookmarks.add(folder("Notes", "Notes"));
        block_on(workspace.save_bookmarks(&bookmarks)).unwrap();
    }

    let workspace = block_on(Workspace::load(storage)).unwrap();

    assert_eq!(block_on(workspace.load_bookmarks()).unwrap().len(), 2);
}
