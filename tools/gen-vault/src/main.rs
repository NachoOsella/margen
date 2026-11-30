//! Writes a synthetic Markdown vault for benchmarks, index checks and manual exploration.
//!
//! The output depends only on `--seed` and `--notes`: the same arguments write the same bytes, and
//! each note's content depends only on its own number. Every wikilink names a note of the same
//! vault, so `--check` can require the index to resolve all of them.

use std::collections::BTreeSet;
use std::error::Error;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use core_index::Index;
use core_vault::VaultPath;

const DEFAULT_NOTES: usize = 10_000;
const DEFAULT_SEED: u64 = 1;
/// Paragraphs per note. With the fixed blocks around them, the default vault lands near 50 MB.
const PARAGRAPHS: usize = 16;
/// Domain separators that keep a note's name and its content on independent random streams.
const PLAN_DOMAIN: u64 = 0x6a09_e667_f3bc_c908;
const CONTENT_DOMAIN: u64 = 0xbb67_ae85_84ca_a73b;

const FOLDERS: &[&str] = &[
    "Inbox",
    "Projects/Atlas",
    "Projects/Beacon",
    "Projects/Cinder",
    "References",
    "Reading",
    "Daily",
    "Meetings",
    "People",
    "Ideas",
    "Areas/Health",
    "Areas/Work",
    "Clippings",
    "Archive",
];

const NOUNS: &[&str] = &[
    "Latency budget",
    "Reading queue",
    "Inbox capture",
    "Local models",
    "Privacy tradeoffs",
    "Sync design",
    "Search ranking",
    "Backlink map",
    "Daily review",
    "Meeting notes",
    "Project brief",
    "Retro notes",
    "Spaced repetition",
    "Knowledge graph",
    "Index rebuild",
    "Markdown source",
    "Offline first",
    "Conflict recovery",
    "Keyboard navigation",
    "Theme tokens",
    "Revisión semanal",
    "Notas de lectura",
    "Diseño de sincronización",
    "Cola de lectura",
];

const TAGS: &[&str] = &[
    "draft",
    "reference",
    "reading",
    "meeting",
    "idea",
    "decision",
    "question",
    "todo",
    "review",
    "source",
];

const STATUSES: &[&str] = &["active", "archived", "someday"];

const TOPICS: &[&str] = &[
    "folders",
    "index",
    "sync",
    "search",
    "backlinks",
    "privacy",
    "latency",
    "reading",
    "projects",
    "tags",
];

const SENTENCES: &[&str] = &[
    "A short note read twice beats a long note never opened.",
    "The reading queue keeps growing while every note stays specific.",
    "Local models make note-taking private again at the cost of latency.",
    "Backlinks turn a loose list of files into a graph worth walking.",
    "Search only matters when the vault is large enough to hide things.",
    "A folder is a promise about where a thought will be found later.",
    "The index rebuilds from the files, so the files stay the source of truth.",
    "Offline first means the editor never waits for the network.",
    "A conflict is cheap to fix when both versions survive on disk.",
    "Tags cut across folders, which is why they drift without review.",
    "Keyboard navigation keeps the hands where the thinking happens.",
    "A daily note is a place to put the thought until it finds a home.",
    "The best table is the one that answers a question at a glance.",
    "Code blocks belong in notes more often than people admit.",
    "A callout earns its space only when it changes what you do next.",
    "Frontmatter is metadata until a panel needs to show it.",
    "The quick switcher is a search box that expects a name, not a phrase.",
    "Every feature that writes files has to survive an external edit.",
    "A vault that opens in Obsidian is a vault that survives the app.",
    "Writing first and filing later keeps the friction low.",
    "The prototype earns its keep by making the hard parts visible early.",
    "Rename is cheap; rewriting every link that named the old file is not.",
];

const DISPLAY: &[&str] = &[
    "the follow-up",
    "an earlier entry",
    "the summary",
    "this note",
    "the source",
];

struct Options {
    out: PathBuf,
    notes: usize,
    seed: u64,
    check: bool,
}

struct NotePlan {
    number: usize,
    /// Vault-relative path, extension included.
    path: String,
    title: String,
    noun: &'static str,
    folder: &'static str,
}

#[derive(Debug)]
struct Report {
    notes: usize,
    bytes: u64,
    elapsed: Duration,
    check: Option<IndexReport>,
}

#[derive(Debug)]
struct IndexReport {
    notes: usize,
    links: usize,
    unresolved: usize,
    tags: usize,
    with_backlinks: usize,
    elapsed: Duration,
}

fn main() -> ExitCode {
    match run(std::env::args().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("gen-vault: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: impl Iterator<Item = String>) -> Result<(), Box<dyn Error>> {
    let Some(options) = parse_args(args)? else {
        return Ok(());
    };
    let report = generate(&options)?;
    print_report(&report);
    Ok(())
}

fn print_help() {
    println!(
        "\
gen-vault: write a synthetic Markdown vault

usage: gen-vault <DIR> [--notes N] [--seed S] [--check]

  <DIR>       vault folder to write; it must be missing or empty
  --notes N   notes to write (default {DEFAULT_NOTES}, about 50 MB)
  --seed S    seed for the deterministic generator (default {DEFAULT_SEED})
  --check     index the result with core-index and fail on an unresolved link

Notes carry frontmatter, a folder, tags, tables, code blocks and wikilinks that name other
notes of the same vault. The same --seed and --notes always write the same bytes."
    );
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Option<Options>, Box<dyn Error>> {
    let mut out = None;
    let mut notes = DEFAULT_NOTES;
    let mut seed = DEFAULT_SEED;
    let mut check = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(None);
            }
            "--notes" => notes = number("--notes", &value("--notes", &mut args)?)?,
            "--seed" => seed = number("--seed", &value("--seed", &mut args)?)?,
            "--check" => check = true,
            flag if flag.starts_with('-') => {
                return Err(format!("unknown option {flag}; see --help").into());
            }
            directory => {
                if out.replace(PathBuf::from(directory)).is_some() {
                    return Err("only one output directory is accepted; see --help".into());
                }
            }
        }
    }

    let Some(out) = out else {
        return Err("missing output directory; see --help".into());
    };
    if notes == 0 {
        return Err("--notes must be at least 1".into());
    }
    Ok(Some(Options {
        out,
        notes,
        seed,
        check,
    }))
}

fn value(flag: &str, args: &mut impl Iterator<Item = String>) -> Result<String, Box<dyn Error>> {
    args.next()
        .ok_or_else(|| format!("{flag} needs a value").into())
}

fn number<T>(flag: &str, raw: &str) -> Result<T, Box<dyn Error>>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    raw.parse::<T>()
        .map_err(|error| format!("{flag} is not a number: {raw} ({error})").into())
}

fn generate(options: &Options) -> Result<Report, Box<dyn Error>> {
    let start = Instant::now();
    prepare_output(&options.out)?;

    let plans: Vec<NotePlan> = (0..options.notes)
        .map(|number| plan_note(options.seed, number))
        .collect();
    let folders: BTreeSet<&str> = plans.iter().map(|plan| plan.folder).collect();
    for folder in folders {
        fs::create_dir_all(options.out.join(folder))?;
    }

    let mut bytes = 0u64;
    for plan in &plans {
        let source = render(options.seed, plan, options.notes);
        bytes += source.len() as u64;
        write_note(&options.out.join(&plan.path), &source)?;
    }

    let check = if options.check {
        Some(index_vault(&options.out, &plans)?)
    } else {
        None
    };
    Ok(Report {
        notes: plans.len(),
        bytes,
        elapsed: start.elapsed(),
        check,
    })
}

/// The destination is created when missing, but never filled in: an existing folder has to be
/// empty, so a run cannot overwrite a vault or mix its notes with another run's.
fn prepare_output(out: &Path) -> Result<(), Box<dyn Error>> {
    match fs::symlink_metadata(out) {
        Ok(metadata) => {
            if metadata.is_symlink() {
                return Err(
                    format!("{} is a symbolic link, not a directory", out.display()).into(),
                );
            }
            if !metadata.is_dir() {
                return Err(format!("{} is not a directory", out.display()).into());
            }
            if fs::read_dir(out)?.next().is_some() {
                return Err(format!("{} is not empty", out.display()).into());
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir_all(out)?,
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// `create_new` makes a racing file or symlink an error instead of a note to write through.
fn write_note(path: &Path, source: &str) -> Result<(), Box<dyn Error>> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(source.as_bytes())?;
    Ok(())
}

/// The name, folder and title of one note. Pure in `(seed, number)`, so links can name any note
/// without generating its content first.
fn plan_note(seed: u64, number: usize) -> NotePlan {
    let mut rng = Rng::for_note(seed, number, PLAN_DOMAIN);
    let folder = FOLDERS[rng.below(FOLDERS.len())];
    let noun = NOUNS[rng.below(NOUNS.len())];
    let title = format!("{noun} {number:05}");
    NotePlan {
        number,
        path: format!("{folder}/{title}.md"),
        title,
        noun,
        folder,
    }
}

fn render(seed: u64, plan: &NotePlan, notes: usize) -> String {
    let mut rng = Rng::for_note(seed, plan.number, CONTENT_DOMAIN);
    let mut source = String::with_capacity(5_500);

    let tag = TAGS[rng.below(TAGS.len())];
    let area = plan.folder.to_lowercase().replace('/', "-");
    source.push_str("---\n");
    source.push_str(&format!(
        "aliases: [\"{} (working copy)\", \"{} backlog\"]\n",
        plan.title, plan.noun
    ));
    source.push_str(&format!("tags: [{tag}, area/{area}]\n"));
    if notes > 1 {
        let related = plan_note(seed, pick_target(&mut rng, plan.number, notes));
        // A frontmatter value may hold a link; the index reads it before the body.
        source.push_str(&format!("related: [\"[[{}]]\"]\n", related.title));
    }
    source.push_str(&format!(
        "status: {}\n",
        STATUSES[rng.below(STATUSES.len())]
    ));
    source.push_str("---\n\n");

    source.push_str(&format!("# {}\n\n", plan.title));
    source.push_str(&format!(
        "{} #{tag}\n\n",
        SENTENCES[rng.below(SENTENCES.len())]
    ));

    for _ in 0..PARAGRAPHS {
        for _ in 0..3 {
            source.push_str(SENTENCES[rng.below(SENTENCES.len())]);
            source.push(' ');
        }
        if notes > 1 {
            let target = plan_note(seed, pick_target(&mut rng, plan.number, notes));
            source.push_str(&format!(
                "{} keeps the {} record close.",
                wikilink(&mut rng, &target),
                TOPICS[rng.below(TOPICS.len())]
            ));
        } else {
            source.push_str("Every vault starts with a single note.");
        }
        source.push_str("\n\n");
    }

    source.push_str("> [!note] Follow-up\n> ");
    source.push_str(SENTENCES[rng.below(SENTENCES.len())]);
    if notes > 1 {
        let target = plan_note(seed, pick_target(&mut rng, plan.number, notes));
        source.push_str(&format!(" Follow up in {}.", wikilink(&mut rng, &target)));
    }
    source.push_str("\n\n");

    source.push_str("## Observations\n\n");
    source.push_str(&format!("- {}\n", SENTENCES[rng.below(SENTENCES.len())]));
    if notes > 1 {
        let first = plan_note(seed, pick_target(&mut rng, plan.number, notes));
        let second = plan_note(seed, pick_target(&mut rng, plan.number, notes));
        source.push_str(&format!(
            "- Cross-checked {} and {}.\n",
            wikilink(&mut rng, &first),
            wikilink(&mut rng, &second)
        ));
    }
    source.push_str(&format!(
        "- [ ] Revisit the {} notes in `{}`.\n",
        TOPICS[rng.below(TOPICS.len())],
        plan.folder
    ));
    source.push_str(&format!("- [x] Filed under {}.\n\n", plan.folder));

    source.push_str("## Summary\n\n");
    source.push_str("| Field | Value |\n| --- | --- |\n");
    source.push_str(&format!("| Folder | {} |\n", plan.folder));
    source.push_str(&format!("| Notes in vault | {notes} |\n"));
    source.push_str(&format!(
        "| Status | {} |\n",
        STATUSES[rng.below(STATUSES.len())]
    ));
    source.push_str(&format!("| Tag | `#{tag}` |\n\n"));

    source.push_str("## Snippet\n\n```rust\n");
    source.push_str(&format!(
        "fn pinned(notes: &[Note]) -> usize {{\n    // Note {} of the synthetic vault.\n    notes.iter().filter(|note| note.pinned).count()\n}}\n",
        plan.number
    ));
    source.push_str("```\n");

    source
}

/// One of the link forms the index has to resolve: by stem, with an alias, by full path, with a
/// heading, or as an embed.
fn wikilink(rng: &mut Rng, target: &NotePlan) -> String {
    match rng.below(5) {
        0 => format!("[[{}]]", target.title),
        1 => format!("[[{}|{}]]", target.title, DISPLAY[rng.below(DISPLAY.len())]),
        2 => format!("[[{}]]", target.path.trim_end_matches(".md")),
        3 => format!("[[{}#Observations]]", target.title),
        _ => format!("![[{}]]", target.title),
    }
}

/// A note other than `from`, never out of bounds and never `from` itself.
fn pick_target(rng: &mut Rng, from: usize, notes: usize) -> usize {
    let offset = 1 + rng.below(notes - 1);
    (from + offset) % notes
}

/// Read the written vault back and index it, so `--check` tests the files and not the generator.
fn index_vault(root: &Path, plans: &[NotePlan]) -> Result<IndexReport, Box<dyn Error>> {
    let start = Instant::now();
    let mut index = Index::new();
    for plan in plans {
        let path = VaultPath::new(&plan.path)?;
        let source = fs::read_to_string(root.join(&plan.path))?;
        index.upsert(path, &source);
    }

    let links: usize = index
        .notes()
        .map(|note| {
            note.links
                .iter()
                .filter(|link| !link.target.trim().is_empty())
                .count()
        })
        .sum();
    let unresolved = index.unresolved_links().len();
    let with_backlinks = index
        .notes()
        .filter(|note| !index.backlinks(&note.path).is_empty())
        .count();

    if index.len() != plans.len() {
        return Err(format!("indexed {} of {} generated notes", index.len(), plans.len()).into());
    }
    if unresolved > 0 {
        return Err(format!("{unresolved} of {links} wikilinks do not resolve").into());
    }
    Ok(IndexReport {
        notes: index.len(),
        links,
        unresolved,
        tags: index.tags().len(),
        with_backlinks,
        elapsed: start.elapsed(),
    })
}

fn print_report(report: &Report) {
    println!(
        "wrote {} notes, {:.1} MB, in {:.2} s",
        report.notes,
        report.bytes as f64 / 1_000_000.0,
        report.elapsed.as_secs_f64()
    );
    if let Some(check) = &report.check {
        println!(
            "indexed {} notes: {} links ({} unresolved), {} tags, {} with backlinks, in {:.2} s",
            check.notes,
            check.links,
            check.unresolved,
            check.tags,
            check.with_backlinks,
            check.elapsed.as_secs_f64()
        );
    }
}

/// A deterministic xorshift64* stream. Seeded per note so output does not depend on how many
/// notes the run writes or in which order it visits them.
struct Rng(u64);

impl Rng {
    fn for_note(seed: u64, number: usize, domain: u64) -> Self {
        let mixed = mix((seed ^ domain) ^ (number as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        // Xorshift reaches zero only from zero.
        Self(mixed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, bound: usize) -> usize {
        debug_assert!(bound > 0, "an empty choice would divide by zero");
        (self.next_u64() % bound as u64) as usize
    }
}

/// SplitMix64 finalizer: spreads neighbouring note numbers across the whole seed space.
fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn options(out: &Path, notes: usize, seed: u64) -> Options {
        Options {
            out: out.to_path_buf(),
            notes,
            seed,
            check: true,
        }
    }

    fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut found = BTreeMap::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(&directory).expect("the vault is readable") {
                let path = entry.expect("the entry is readable").path();
                if path.is_dir() {
                    pending.push(path);
                    continue;
                }
                let relative = path
                    .strip_prefix(root)
                    .expect("the entry is under the root")
                    .to_string_lossy()
                    .replace('\\', "/");
                found.insert(relative, fs::read(&path).expect("the note is readable"));
            }
        }
        found
    }

    #[test]
    fn the_same_seed_writes_the_same_vault() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        generate(&options(first.path(), 12, 7)).unwrap();
        generate(&options(second.path(), 12, 7)).unwrap();
        assert_eq!(files(first.path()), files(second.path()));

        let other = tempfile::tempdir().unwrap();
        generate(&options(other.path(), 12, 8)).unwrap();
        assert_ne!(files(first.path()), files(other.path()));
    }

    #[test]
    fn the_generated_vault_indexes_with_every_link_resolved() {
        let vault = tempfile::tempdir().unwrap();
        let report = generate(&options(vault.path(), 24, 3)).unwrap();
        let check = report.check.expect("--check ran");

        assert_eq!(check.notes, 24);
        assert_eq!(check.unresolved, 0);
        assert!(
            check.links > 24,
            "each note links to others: {}",
            check.links
        );
        assert!(
            check.tags > 1,
            "frontmatter and inline tags: {}",
            check.tags
        );
        assert!(check.with_backlinks > 0, "links point back at notes");
    }

    #[test]
    fn a_single_note_vault_needs_no_links() {
        let vault = tempfile::tempdir().unwrap();
        let report = generate(&options(vault.path(), 1, 1)).unwrap();
        let check = report.check.expect("--check ran");

        assert_eq!(check.notes, 1);
        assert_eq!(check.links, 0);
        assert_eq!(check.unresolved, 0);
    }

    #[test]
    fn check_fails_when_a_written_link_does_not_resolve() {
        let vault = tempfile::tempdir().unwrap();
        let plan = plan_note(1, 0);
        fs::create_dir_all(vault.path().join(plan.folder)).unwrap();
        fs::write(vault.path().join(&plan.path), "See [[Missing note]].\n").unwrap();

        let error = index_vault(vault.path(), std::slice::from_ref(&plan)).unwrap_err();
        assert!(
            error.to_string().contains("do not resolve"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn refuses_a_non_empty_destination() {
        let vault = tempfile::tempdir().unwrap();
        fs::write(vault.path().join("keep.txt"), "keep me").unwrap();

        let error = generate(&options(vault.path(), 4, 1)).unwrap_err();
        assert!(error.to_string().contains("not empty"), "{error}");
        assert_eq!(
            fs::read_to_string(vault.path().join("keep.txt")).unwrap(),
            "keep me"
        );
        assert_eq!(files(vault.path()).len(), 1);

        let file = vault.path().join("destination.md");
        fs::write(&file, "not a folder").unwrap();
        let error = generate(&options(&file, 4, 1)).unwrap_err();
        assert!(error.to_string().contains("not a directory"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_symlinked_destination() {
        let target = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let link = parent.path().join("vault");
        std::os::unix::fs::symlink(target.path(), &link).unwrap();

        let error = generate(&options(&link, 4, 1)).unwrap_err();
        assert!(error.to_string().contains("symbolic link"), "{error}");
        assert!(files(target.path()).is_empty());
    }
}
