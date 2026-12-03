//! The sample vault is the contract with the reading view and the index: these tests index real
//! notes and assert what the panels will show.

use std::path::{Path, PathBuf};

use core_index::{Index, QueryError};
use core_vault::VaultPath;

const PITCH: &str = "Pitches/Local LLMs make note-taking private again.md";
const CATEGORY: &str = "References/Pitches.md";

fn path(value: &str) -> VaultPath {
    VaultPath::new(value).expect("the test path is valid")
}

fn sample_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sample-vault")
}

fn sample_paths() -> Vec<VaultPath> {
    let root = sample_root();
    let mut files = tracked_markdown(&root).unwrap_or_else(|| {
        let mut fallback = Vec::new();
        collect_markdown(&root, &mut fallback);
        fallback
    });
    files.sort();
    files
        .iter()
        .map(|file| {
            let relative = file
                .strip_prefix(&root)
                .expect("the fixture is under the root");
            path(&relative.to_string_lossy().replace('\\', "/"))
        })
        .collect()
}

fn sample_vault() -> Index {
    let mut index = Index::new();
    for path in sample_paths() {
        let source = fixture(path.as_str());
        index.upsert(path, &source);
    }
    index
}

fn tracked_markdown(root: &Path) -> Option<Vec<PathBuf>> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z"])
        .output()
        .ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }
    let mut files = Vec::new();
    for entry in output.stdout.split(|&byte| byte == 0) {
        if entry.is_empty() {
            continue;
        }
        let rel = std::str::from_utf8(entry).ok()?;
        let rel_path = Path::new(rel);
        if rel_path.components().any(|component| {
            component
                .as_os_str()
                .to_str()
                .is_some_and(|name| name.starts_with('.'))
        }) {
            continue;
        }
        if rel_path
            .extension()
            .is_some_and(|extension| extension == "md")
        {
            files.push(root.join(rel_path));
        }
    }
    (!files.is_empty()).then_some(files)
}

fn collect_markdown(directory: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries {
        let path = entry.expect("the fixture entry is readable").path();
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with('.'))
        {
            continue;
        }
        if path.is_dir() {
            collect_markdown(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "md") {
            files.push(path);
        }
    }
}

fn fixture(path: &str) -> String {
    std::fs::read_to_string(sample_root().join(path)).expect("the fixture note is readable")
}

#[test]
fn indexes_every_note_in_the_vault() {
    let index = sample_vault();
    let expected = sample_paths();
    assert_eq!(index.len(), expected.len());
    assert_eq!(index.paths().count(), expected.len());
    assert!(expected.iter().all(|path| index.contains(path)));

    let note = index.note(&path(PITCH)).expect("the pitch is indexed");
    assert_eq!(note.title, "Local LLMs make note-taking private again");
    assert_eq!(note.path.as_str(), PITCH);
    assert_eq!(note.source(), fixture(PITCH));
    assert!(note.aliases.is_empty());
}

#[test]
fn resolves_full_paths_stems_and_case() {
    let index = sample_vault();
    let source = path("Daily/2026-07-19.md");
    assert_eq!(
        index
            .resolve(&source, "Pitches")
            .expect("the category stem")
            .as_str(),
        CATEGORY
    );
    assert_eq!(
        index
            .resolve(&source, "index/config")
            .expect("the path")
            .as_str(),
        "index/config.md"
    );
    assert_eq!(
        index
            .resolve(&source, "INDEX/skill.MD")
            .expect("the path, any case")
            .as_str(),
        "index/SKILL.md"
    );
    assert_eq!(
        index
            .resolve(&source, "2026-08-12")
            .expect("a daily stem")
            .as_str(),
        "Daily/2026-08-12.md"
    );
    assert_eq!(
        index
            .resolve(&source, "Local LLMs make note-taking private again")
            .expect("the pitch stem")
            .as_str(),
        PITCH
    );
    assert!(index.resolve(&source, "Missing/Pitches").is_none());
    assert!(index.resolve(&source, "margen-diagram.png").is_none());
    assert!(index.resolve(&source, "  ").is_none());
}

#[test]
fn the_pitch_has_exactly_seven_backlinks() {
    let index = sample_vault();
    let backlinks = index.backlinks(&path(PITCH));
    assert_eq!(backlinks.len(), 7);
    assert_eq!(index.backlink_count(&path(PITCH)), 7);

    let sources: Vec<&str> = backlinks
        .iter()
        .map(|backlink| backlink.source.as_str())
        .collect();
    assert_eq!(
        sources,
        [
            "index/active-projects.md",
            "index/by-area.md",
            "index/this-week.md",
            "Pitches/Open source design tools grew up in 2026.md",
            "Pitches/Self-hosting is a design problem.md",
            "Pitches/The productivity workflow after infinite context.md",
            "Pitches/Why designers should ship their own tools.md",
        ]
    );
    for backlink in &backlinks {
        assert!(
            backlink
                .context
                .contains("Local LLMs make note-taking private again"),
            "{}",
            backlink.context
        );
        assert!(backlink.line > 0);
    }
}

#[test]
fn wikilinks_in_frontmatter_are_backlinks() {
    let index = sample_vault();
    let backlinks = index.backlinks(&path(CATEGORY));
    assert_eq!(backlinks.len(), 5);
    for backlink in &backlinks {
        assert!(backlink.source.as_str().starts_with("Pitches/"));
        assert_eq!(backlink.line, 3);
        assert!(
            backlink.context.contains("[[Pitches]]"),
            "{}",
            backlink.context
        );
    }
}

#[test]
fn reports_the_one_unresolved_fixture_link() {
    let index = sample_vault();
    let unresolved = index.unresolved_links();
    assert_eq!(unresolved.len(), 1);
    assert_eq!(unresolved[0].target, "margen-diagram.png");
    assert_eq!(
        unresolved[0].source.as_str(),
        "System & Maintenance/Markdown kitchen sink.md"
    );
}

#[test]
fn counts_tags_with_nested_prefixes() {
    let index = sample_vault();
    let tags = index.tags();
    let count = |name: &str| {
        tags.iter()
            .find(|entry| entry.tag == name)
            .map_or(0, |entry| entry.count)
    };

    assert_eq!(tags.len(), 26);
    assert_eq!(count("index"), 9);
    assert_eq!(count("ux"), 5);
    assert_eq!(count("daily"), 4);
    assert_eq!(count("draft"), 3);
    assert_eq!(count("missing"), 0);
    assert_eq!(tags[0].tag, "index");
    assert_eq!(tags[0].count, 9);
    assert!(tags.windows(2).all(|pair| pair[0].count >= pair[1].count));
}

#[test]
fn quick_switch_finds_the_pitch_first() {
    let index = sample_vault();
    assert_eq!(index.quick_switch("llm priv", 5)[0].path.as_str(), PITCH);
    assert_eq!(index.quick_switch("private llm", 5)[0].path.as_str(), PITCH);
}

#[test]
fn quick_switch_without_a_query_lists_titles_alphabetically() {
    let index = sample_vault();
    let matches = index.quick_switch("", usize::MAX);
    let titles: Vec<&str> = matches.iter().map(|entry| entry.title.as_str()).collect();
    assert_eq!(
        titles[..4],
        ["2026-07-19", "2026-08-10", "2026-08-11", "2026-08-12"]
    );
    assert_eq!(matches.len(), index.len());
    assert_eq!(index.quick_switch("", 4), matches[..4]);
    assert!(index.quick_switch("", 0).is_empty());
}

#[test]
fn quick_switch_matches_an_alias() {
    let mut index = Index::new();
    index.upsert(
        path("Notes/One.md"),
        "---\naliases: [the privacy memo]\n---\n\nBody.\n",
    );
    index.upsert(path("Notes/Two.md"), "Body.\n");

    let matches = index.quick_switch("privacy memo", 5);
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].path.as_str(), "Notes/One.md");
}

#[test]
fn search_requires_every_plain_word() {
    let index = sample_vault();
    let hits = index.search("latency paragraph", 10).unwrap();
    let paths: Vec<&str> = hits.iter().map(|hit| hit.path.as_str()).collect();
    assert_eq!(paths.len(), 2);
    assert!(paths.contains(&"index/this-week.md"));
    assert!(paths.contains(&"Daily/2026-08-11.md"));
    for hit in &hits {
        assert!(!hit.snippets.is_empty());
        assert!(
            hit.snippets
                .iter()
                .any(|snippet| snippet.text.contains("latency"))
        );
    }
    assert!(index.search("latency zoetrope", 10).unwrap().is_empty());
}

#[test]
fn search_supports_exact_phrases() {
    let index = sample_vault();
    let hits = index.search("\"three-command exercise\"", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path.as_str(), PITCH);
    assert!(hits[0].snippets[0].text.contains("three-command exercise"));
    assert!(
        index
            .search("\"exercise three-command\"", 10)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn search_filters_by_tag() {
    let index = sample_vault();
    let hits = index.search("tag:#ux", 20).unwrap();
    assert_eq!(hits.len(), 5);
    assert!(
        hits.iter()
            .all(|hit| hit.path.as_str().starts_with("Notes/UX/"))
    );
    assert!(hits.iter().all(|hit| hit.snippets.is_empty()));
    assert_eq!(index.search("tag:draft", 20).unwrap().len(), 3);
    assert!(index.search("tag:missing", 20).unwrap().is_empty());
}

#[test]
fn search_filters_by_path_and_file_name() {
    let index = sample_vault();
    let hits = index.search("tag:#draft path:pitches", 20).unwrap();
    assert_eq!(hits.len(), 3);
    assert!(
        hits.iter()
            .all(|hit| hit.path.as_str().starts_with("Pitches/"))
    );

    let hits = index.search("file:active-projects", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path.as_str(), "index/active-projects.md");
    assert!(index.search("file:missing", 10).unwrap().is_empty());
}

#[test]
fn search_supports_regex() {
    let index = sample_vault();
    let hits = index.search("/local (models|install)/", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path.as_str(), PITCH);
    assert_eq!(hits[0].snippets.len(), 3);
    let lines: Vec<usize> = hits[0]
        .snippets
        .iter()
        .map(|snippet| snippet.line)
        .collect();
    assert_eq!(lines, [7, 13, 20]);
    for snippet in &hits[0].snippets {
        assert!(!snippet.ranges.is_empty());
        for range in &snippet.ranges {
            let matched = &snippet.text[range.clone()];
            assert!(matched.to_lowercase().starts_with("local "), "{matched:?}");
        }
    }

    assert!(matches!(
        index.search("/[unclosed/", 10),
        Err(QueryError::InvalidRegex(_))
    ));
    assert_eq!(
        index.search("\"unclosed", 10),
        Err(QueryError::UnclosedQuote)
    );
    assert_eq!(
        index.search("/unclosed", 10),
        Err(QueryError::UnclosedRegex)
    );
}

#[test]
fn search_snippets_highlight_their_matches() {
    let index = sample_vault();
    let hits = index.search("privacy", 10).unwrap();
    let hit = hits
        .iter()
        .find(|hit| hit.path.as_str() == PITCH)
        .expect("the pitch mentions privacy");
    assert!(!hit.snippets.is_empty());
    for snippet in &hit.snippets {
        assert!(snippet.line > 0);
        for range in &snippet.ranges {
            let matched = &snippet.text[range.clone()];
            assert!(matched.eq_ignore_ascii_case("privacy"), "{matched:?}");
        }
    }

    assert!(index.search("", 10).unwrap().is_empty());
    assert_eq!(index.search("tag:#index", 3).unwrap().len(), 3);
}

#[test]
fn rename_keeps_links_that_match_the_stem() {
    let mut index = sample_vault();
    let from = path(PITCH);
    let to = path("Archive/Local LLMs make note-taking private again.md");

    assert!(index.rename(&from, to.clone()));
    assert!(!index.contains(&from));
    assert_eq!(index.backlink_count(&to), 7);
    assert!(
        index
            .unresolved_links()
            .iter()
            .all(|link| link.target != "Local LLMs make note-taking private again")
    );
    assert_eq!(index.quick_switch("llm priv", 1)[0].path, to);
}

#[test]
fn rename_to_a_new_stem_unresolves_links() {
    let mut index = sample_vault();
    assert!(index.rename(&path("index/config.md"), path("index/settings.md")));

    let unresolved = index.unresolved_links();
    let config: Vec<_> = unresolved
        .iter()
        .filter(|link| link.target == "config")
        .collect();
    assert_eq!(config.len(), 3);
    assert!(index.backlinks(&path("index/config.md")).is_empty());
}

#[test]
fn upsert_and_remove_update_backlinks_and_search() {
    let mut index = sample_vault();
    let daily = path("Daily/2026-08-12.md");
    let sabbatical = path("Journal/Sabbatical notes.md");
    let before = index.backlink_count(&sabbatical);

    let changed = format!(
        "{}\nAdded [[Sabbatical notes]] and a zoetrope.\n",
        fixture("Daily/2026-08-12.md")
    );
    index.upsert(daily.clone(), &changed);
    assert_eq!(index.backlink_count(&sabbatical), before + 1);
    assert_eq!(index.search("zoetrope", 10).unwrap().len(), 1);

    assert!(index.remove(&daily));
    assert_eq!(index.backlink_count(&sabbatical), before);
    assert!(index.search("zoetrope", 10).unwrap().is_empty());
    assert!(!index.remove(&daily));
}

#[test]
fn removing_a_note_keeps_the_links_that_pointed_at_it() {
    let mut index = sample_vault();
    assert!(index.remove(&path("index/active-projects.md")));
    assert_eq!(index.backlink_count(&path(PITCH)), 6);
}
