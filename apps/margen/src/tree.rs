//! The mock vault tree shown in the explorer.
//!
//! This is sample data, not the vault itself: `core-vault` will produce the same nodes from disk
//! and hand them to the sidebar renderer once the workspace is wired.

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Folder,
    File,
    Pdf,
}

pub struct Node {
    pub key: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    pub children: &'static [Node],
}

/// Collapsed by default, as in the reference.
pub const DEFAULT_COLLAPSED: &[&str] = &[
    "assets",
    "daily",
    "journal",
    "personal",
    "references",
    "system",
];

pub const ACTIVE_FILE: &str = "index-active-projects";

const UX: &[Node] = &[
    Node {
        key: "ux-accessibility",
        name: "Accessibility is a floor not a ceiling",
        kind: Kind::File,
        children: &[],
    },
    Node {
        key: "ux-affordances",
        name: "Affordances tell users what is possible",
        kind: Kind::File,
        children: &[],
    },
    Node {
        key: "ux-heuristics",
        name: "Heuristics are guardrails not rules",
        kind: Kind::File,
        children: &[],
    },
    Node {
        key: "ux-hierarchy",
        name: "Hierarchy is a promise about what matters",
        kind: Kind::File,
        children: &[],
    },
    Node {
        key: "ux-research",
        name: "Research replaces guessing with witnesses",
        kind: Kind::File,
        children: &[],
    },
];

const NOTES: &[Node] = &[Node {
    key: "notes-ux",
    name: "UX",
    kind: Kind::Folder,
    children: UX,
}];

const INDEX: &[Node] = &[
    Node {
        key: "index-active-projects",
        name: "active-projects",
        kind: Kind::File,
        children: &[],
    },
    Node {
        key: "index-by-area",
        name: "by-area",
        kind: Kind::File,
        children: &[],
    },
    Node {
        key: "index-config",
        name: "config",
        kind: Kind::File,
        children: &[],
    },
    Node {
        key: "index-orphans",
        name: "orphans",
        kind: Kind::File,
        children: &[],
    },
    Node {
        key: "index-skill",
        name: "SKILL",
        kind: Kind::File,
        children: &[],
    },
    Node {
        key: "index-stalled",
        name: "stalled",
        kind: Kind::File,
        children: &[],
    },
    Node {
        key: "index-this-week",
        name: "this-week",
        kind: Kind::File,
        children: &[],
    },
];

const PITCHES: &[Node] = &[
    Node {
        key: "pitches-local-llms",
        name: "Local LLMs make note-taking private again",
        kind: Kind::File,
        children: &[],
    },
    Node {
        key: "pitches-open-source",
        name: "Open source design tools grew up in 2026",
        kind: Kind::File,
        children: &[],
    },
    Node {
        key: "pitches-self-hosting",
        name: "Self-hosting is a design problem",
        kind: Kind::File,
        children: &[],
    },
    Node {
        key: "pitches-productivity",
        name: "The productivity workflow after infinite context",
        kind: Kind::File,
        children: &[],
    },
    Node {
        key: "pitches-designers",
        name: "Why designers should ship their own tools",
        kind: Kind::File,
        children: &[],
    },
];

pub const TREE: &[Node] = &[
    Node {
        key: "assets",
        name: "Assets",
        kind: Kind::Folder,
        children: &[],
    },
    Node {
        key: "daily",
        name: "Daily",
        kind: Kind::Folder,
        children: &[],
    },
    Node {
        key: "index",
        name: "index",
        kind: Kind::Folder,
        children: INDEX,
    },
    Node {
        key: "journal",
        name: "Journal",
        kind: Kind::Folder,
        children: &[],
    },
    Node {
        key: "notes",
        name: "Notes",
        kind: Kind::Folder,
        children: NOTES,
    },
    Node {
        key: "personal",
        name: "Personal & Identity",
        kind: Kind::Folder,
        children: &[],
    },
    Node {
        key: "pitches",
        name: "Pitches",
        kind: Kind::Folder,
        children: PITCHES,
    },
    Node {
        key: "references",
        name: "References",
        kind: Kind::Folder,
        children: &[],
    },
    Node {
        key: "system",
        name: "System & Maintenance",
        kind: Kind::Folder,
        children: &[],
    },
    Node {
        key: "junk-skeuomorphism",
        name: "JUNK_skeuomorphism-2018",
        kind: Kind::Pdf,
        children: &[],
    },
    Node {
        key: "ref-color-theory",
        name: "REF_color-theory-fundamentals",
        kind: Kind::Pdf,
        children: &[],
    },
    Node {
        key: "ref-ja-principles",
        name: "REF_ja-principles",
        kind: Kind::Pdf,
        children: &[],
    },
    Node {
        key: "welcome",
        name: "Welcome",
        kind: Kind::File,
        children: &[],
    },
];
