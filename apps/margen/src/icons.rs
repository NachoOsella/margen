//! The small line icons the shell uses, drawn as inline SVG and tinted by `.color()`.
//!
//! Rune ships component glyphs (checks, chevrons, close) but no general icon catalog, so these
//! follow the 16-point, 1.25-stroke outline style of the reference.

use rune::Icon;

pub static PALETTE: Icon = Icon {
    name: "margen-palette",
    view: 16.0,
    body: r#"<path d="M8 2a6 6 0 1 0 0 12h.9a1.2 1.2 0 0 0 .9-2 1.1 1.1 0 0 1 .9-1.8h.8A2.5 2.5 0 0 0 14 7.7 5.9 5.9 0 0 0 8 2Z" stroke="currentColor" stroke-linejoin="round"/>
        <circle cx="4.9" cy="8" r=".75" fill="currentColor"/><circle cx="6.7" cy="5.3" r=".75" fill="currentColor"/>
        <circle cx="9.8" cy="5.1" r=".75" fill="currentColor"/><circle cx="11.5" cy="7.6" r=".75" fill="currentColor"/>"#,
};

pub static KEYBOARD: Icon = Icon {
    name: "margen-keyboard",
    view: 16.0,
    body: r#"<rect x="1.7" y="3.4" width="12.6" height="9.2" rx="1.6" stroke="currentColor"/>
        <path d="M4.2 6.2h.1m2.4 0h.1m2.4 0h.1m2.4 0h.1M4.2 8.4h.1m2.4 0h.1m2.4 0h.1m2.4 0h.1M5.9 10.5h4.2" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static SIDEBAR: Icon = Icon {
    name: "margen-sidebar",
    view: 16.0,
    body: r#"<rect x="2.5" y="3.5" width="11" height="9" rx="1.5" stroke="currentColor"/>
        <path d="M6.5 3.5V12.5" stroke="currentColor"/>
        <path d="M3.7 4.6h1.8v6.8H3.7Z" fill="currentColor"/>"#,
};

pub static SIDEBAR_RIGHT: Icon = Icon {
    name: "margen-sidebar-right",
    view: 16.0,
    body: r#"<rect x="2.5" y="3.5" width="11" height="9" rx="1.5" stroke="currentColor"/>
        <path d="M9.5 3.5V12.5" stroke="currentColor"/>
        <path d="M10.5 4.6h1.8v6.8h-1.8Z" fill="currentColor"/>"#,
};

pub static COLLAPSE_RIGHT: Icon = Icon {
    name: "margen-collapse-right",
    view: 16.0,
    body: r#"<path d="m3.5 4.5 3.5 3.5-3.5 3.5M8.5 4.5 12 8l-3.5 3.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static BACKLINKS: Icon = Icon {
    name: "margen-backlinks",
    view: 16.0,
    body: r#"<path d="m6.7 9.3 2.6-2.6" stroke="currentColor" stroke-linecap="round"/>
        <path d="m7.6 4.4 1.1-1.1a2.6 2.6 0 0 1 3.7 3.7l-1.1 1.1" stroke="currentColor" stroke-linecap="round"/>
        <path d="m8.4 11.6-1.1 1.1a2.6 2.6 0 0 1-3.7-3.7l1.1-1.1" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static FLASHCARDS: Icon = Icon {
    name: "margen-flashcards",
    view: 16.0,
    body: r#"<rect x="2.5" y="5" width="9.5" height="8" rx="1.5" stroke="currentColor"/>
        <path d="M5 2.5h7a2 2 0 0 1 2 2v6M5 8h4.5M5 10.5h3" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static OUTGOING: Icon = Icon {
    name: "margen-outgoing",
    view: 16.0,
    body: r#"<path d="M4.5 11.5 11.5 4.5M6.2 4.5h5.3v5.3" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static TAGS: Icon = Icon {
    name: "margen-tags",
    view: 16.0,
    body: r#"<path d="M2.5 7.3V3.5a1 1 0 0 1 1-1h3.8a1 1 0 0 1 .7.3l5 5a1 1 0 0 1 0 1.4l-3.8 3.8a1 1 0 0 1-1.4 0l-5-5a1 1 0 0 1-.3-.7Z" stroke="currentColor" stroke-linejoin="round"/>
        <circle cx="5.8" cy="5.8" r="0.9" fill="currentColor"/>"#,
};

pub static OUTLINE: Icon = Icon {
    name: "margen-outline",
    view: 16.0,
    body: r#"<circle cx="2.6" cy="3.8" r="0.8" fill="currentColor"/>
        <circle cx="4.8" cy="8" r="0.8" fill="currentColor"/>
        <circle cx="7" cy="12.2" r="0.8" fill="currentColor"/>
        <path d="M5 3.8h9M7.2 8h7M9.4 12.2h4.8" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static FILES: Icon = Icon {
    name: "margen-files",
    view: 16.0,
    body: r#"<path d="M2.5 5.5c0-.55.45-1 1-1h2.9l1.4 1.4h4.7c.55 0 1 .45 1 1v4.6c0 .55-.45 1-1 1h-9c-.55 0-1-.45-1-1Z" stroke="currentColor" stroke-linejoin="round"/>"#,
};

pub static SEARCH: Icon = Icon {
    name: "margen-search",
    view: 16.0,
    body: r#"<circle cx="7" cy="7" r="4.5" stroke="currentColor"/>
        <path d="M10.4 10.4 14 14" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static BOOKMARK: Icon = Icon {
    name: "margen-bookmark",
    view: 16.0,
    body: r#"<path d="M4 2.5h8v11l-4-3.2-4 3.2Z" stroke="currentColor" stroke-linejoin="round"/>"#,
};

pub static NEW_NOTE: Icon = Icon {
    name: "margen-new-note",
    view: 16.0,
    body: r#"<path d="M8.5 2.5h-5a1 1 0 0 0-1 1v9a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1V8" stroke="currentColor"/>
        <path d="m9.2 11.2-2.4.5.5-2.4 5.9-5.9a1.35 1.35 0 0 1 1.9 1.9Z" stroke="currentColor" stroke-linejoin="round"/>"#,
};

pub static NEW_FOLDER: Icon = Icon {
    name: "margen-new-folder",
    view: 16.0,
    body: r#"<path d="M2.5 5.5c0-.55.45-1 1-1h2.9l1.4 1.4h4.7c.55 0 1 .45 1 1v4.6c0 .55-.45 1-1 1h-9c-.55 0-1-.45-1-1Z" stroke="currentColor" stroke-linejoin="round"/>
        <path d="M8 6.8v3.4M6.3 8.5h3.4" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static SORT: Icon = Icon {
    name: "margen-sort",
    view: 16.0,
    body: r#"<path d="M5 3v10M3 11l2 2 2-2M11 13V3M9 5l2-2 2 2" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static COLLAPSE: Icon = Icon {
    name: "margen-collapse",
    view: 16.0,
    body: r#"<rect x="2.5" y="3.5" width="11" height="9" rx="1.5" stroke="currentColor"/>
        <path d="M2.5 5.8h11" stroke="currentColor"/>"#,
};

pub static CLOSE: Icon = Icon {
    name: "margen-close",
    view: 16.0,
    body: r#"<path d="M4.4 4.4 11.6 11.6M11.6 4.4 4.4 11.6" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static CHEVRON_RIGHT: Icon = Icon {
    name: "margen-chevron-right",
    view: 16.0,
    body: r#"<path d="m6 4 4 4-4 4" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static CHEVRON_DOWN: Icon = Icon {
    name: "margen-chevron-down",
    view: 16.0,
    body: r#"<path d="m4 6 4 4 4-4" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static PLUS: Icon = Icon {
    name: "margen-plus",
    view: 16.0,
    body: r#"<path d="M8 3.5v9M3.5 8h9" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static ARROW_LEFT: Icon = Icon {
    name: "margen-arrow-left",
    view: 16.0,
    body: r#"<path d="M12.5 8h-9M7 3.5 2.5 8 7 12.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static ARROW_RIGHT: Icon = Icon {
    name: "margen-arrow-right",
    view: 16.0,
    body: r#"<path d="M3.5 8h9M9 3.5 13.5 8 9 12.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static ARROW_UP: Icon = Icon {
    name: "margen-arrow-up",
    view: 16.0,
    body: r#"<path d="M8 12.5v-9M3.5 7 8 2.5 12.5 7" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static ARROW_DOWN: Icon = Icon {
    name: "margen-arrow-down",
    view: 16.0,
    body: r#"<path d="M8 3.5v9M3.5 9 8 13.5 12.5 9" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static BOOK_OPEN: Icon = Icon {
    name: "margen-book-open",
    view: 16.0,
    body: r#"<path d="M2.5 3.5h4a1.5 1.5 0 0 1 1.5 1.5v7.5a1.4 1.4 0 0 0-1.4-1.4H2.5Z" stroke="currentColor" stroke-linejoin="round"/>
        <path d="M13.5 3.5h-4A1.5 1.5 0 0 0 8 5v7.5a1.4 1.4 0 0 1 1.4-1.4h4.1Z" stroke="currentColor" stroke-linejoin="round"/>"#,
};

pub static MORE: Icon = Icon {
    name: "margen-more",
    view: 16.0,
    body: r#"<circle cx="3.4" cy="8" r="0.9" fill="currentColor"/>
        <circle cx="8" cy="8" r="0.9" fill="currentColor"/>
        <circle cx="12.6" cy="8" r="0.9" fill="currentColor"/>"#,
};

pub static HELP: Icon = Icon {
    name: "margen-help",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="5.5" stroke="currentColor"/>
        <path d="M6.4 6.2a1.7 1.7 0 1 1 2.5 1.55c-.5.25-.85.65-.85 1.2v.35" stroke="currentColor" stroke-linecap="round"/>
        <circle cx="8" cy="11.6" r="0.55" fill="currentColor"/>"#,
};

pub static SETTINGS: Icon = Icon {
    name: "margen-settings",
    view: 24.0,
    body: r#"<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2Z" stroke="currentColor" stroke-linejoin="round"/>
        <circle cx="12" cy="12" r="3" stroke="currentColor"/>"#,
};

pub static FILE_PLUS: Icon = Icon {
    name: "margen-file-plus",
    view: 16.0,
    body: r#"<path d="M9 2.5H4a1 1 0 0 0-1 1v9a1 1 0 0 0 1 1h3.5" stroke="currentColor" stroke-linejoin="round"/>
        <path d="M9 2.5 13 6.5V9" stroke="currentColor" stroke-linejoin="round"/>
        <path d="M11 11v4M9 13h4" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static FIT: Icon = Icon {
    name: "margen-fit",
    view: 16.0,
    body: r#"<path d="M6 2.5H2.5V6m7.5-3.5h3.5V6m0 4v3.5H10m-4 0H2.5V10" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static GRAPH: Icon = Icon {
    name: "margen-graph",
    view: 16.0,
    body: r#"<circle cx="3.2" cy="3.2" r="1.6" stroke="currentColor"/>
        <circle cx="12.8" cy="3.2" r="1.6" stroke="currentColor"/>
        <circle cx="8" cy="12.8" r="1.6" stroke="currentColor"/>
        <path d="m4.5 4.3 2.7 7M11.5 4.3l-2.7 7M4.8 3.2h6.4" stroke="currentColor" stroke-linecap="round"/>"#,
};

/// Two stacked cards: the study glyph for flashcards and the exam planner.
pub static CARDS: Icon = Icon {
    name: "margen-cards",
    view: 16.0,
    body: r#"<rect x="5.4" y="2.4" width="8.2" height="9.4" rx="1.4" stroke="currentColor"/>
        <path d="M3.6 4.6H3A1.4 1.4 0 0 0 1.6 6v6.2A1.4 1.4 0 0 0 3 13.6h6.2A1.4 1.4 0 0 0 10.6 12.2v-.6" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static CALENDAR: Icon = Icon {
    name: "margen-calendar",
    view: 16.0,
    body: r#"<rect x="2.5" y="3.5" width="11" height="10" rx="1.5" stroke="currentColor"/>
        <path d="M2.5 6.5h11M5.5 2v2.5M10.5 2v2.5" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static TERMINAL: Icon = Icon {
    name: "margen-terminal",
    view: 16.0,
    body: r#"<path d="m4 5 3 3-3 3M8.5 11H12" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static SYNC: Icon = Icon {
    name: "margen-sync",
    view: 16.0,
    body: r#"<path d="M13.2 6.6A5.4 5.4 0 0 0 4.1 4.3L2.9 5.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>
        <path d="M2.8 2.6v2.9h2.9" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>
        <path d="M2.8 9.4a5.4 5.4 0 0 0 9.1 2.3l1.2-1.2" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>
        <path d="M13.2 13.4v-2.9H10.3" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static CHECK: Icon = Icon {
    name: "margen-check",
    view: 16.0,
    body: r#"<path d="m3.5 8.2 2.9 2.8 6.1-6.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static PROP_LIST: Icon = Icon {
    name: "margen-prop-list",
    view: 16.0,
    body: r#"<circle cx="3.2" cy="4" r="0.8" fill="currentColor"/>
        <circle cx="3.2" cy="8" r="0.8" fill="currentColor"/>
        <circle cx="3.2" cy="12" r="0.8" fill="currentColor"/>
        <path d="M6 4h7M6 8h7M6 12h5" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static PROP_TEXT: Icon = Icon {
    name: "margen-prop-text",
    view: 16.0,
    body: r#"<path d="M2.5 4h11M2.5 8h11M2.5 12h7" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static PROP_NUMBER: Icon = Icon {
    name: "margen-prop-number",
    view: 16.0,
    body: r#"<path d="M6.2 2.5 4.9 13.5M11 2.5 9.7 13.5M2.5 6h11M2 10.5h11" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static PROP_BOOL: Icon = Icon {
    name: "margen-prop-bool",
    view: 16.0,
    body: r#"<rect x="2.5" y="5" width="11" height="6" rx="3" stroke="currentColor"/>
        <circle cx="11" cy="8" r="1.8" fill="currentColor"/>"#,
};

pub static PROP_EMPTY: Icon = Icon {
    name: "margen-prop-empty",
    view: 16.0,
    body: r#"<path d="M4 8h8" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static CALLOUT_INFO: Icon = Icon {
    name: "margen-callout-info",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="5.5" stroke="currentColor"/>
        <path d="M8 7v4" stroke="currentColor" stroke-linecap="round"/>
        <circle cx="8" cy="4.8" r="0.6" fill="currentColor"/>"#,
};

pub static CALLOUT_WARNING: Icon = Icon {
    name: "margen-callout-warning",
    view: 16.0,
    body: r#"<path d="M8 2.5 14 13H2Z" stroke="currentColor" stroke-linejoin="round"/>
        <path d="M8 6.5v3.2" stroke="currentColor" stroke-linecap="round"/>
        <circle cx="8" cy="11.6" r="0.55" fill="currentColor"/>"#,
};

pub static CALLOUT_TIP: Icon = Icon {
    name: "margen-callout-tip",
    view: 16.0,
    body: r#"<path d="M6.3 11.5h3.4M6.7 13.5h2.6" stroke="currentColor" stroke-linecap="round"/>
        <path d="M5.6 9.4a3.6 3.6 0 1 1 4.8 0c-.6.5-.9 1.1-.9 1.8H6.5c0-.7-.3-1.3-.9-1.8Z" stroke="currentColor" stroke-linejoin="round"/>"#,
};

pub static CALLOUT_SUCCESS: Icon = Icon {
    name: "margen-callout-success",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="5.5" stroke="currentColor"/>
        <path d="m5.2 8.2 2 2L11 5.8" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static CALLOUT_DANGER: Icon = Icon {
    name: "margen-callout-danger",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="5.5" stroke="currentColor"/>
        <path d="m5.8 5.8 4.4 4.4M10.2 5.8l-4.4 4.4" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static CALLOUT_QUOTE: Icon = Icon {
    name: "margen-callout-quote",
    view: 16.0,
    body: r#"<path d="M3 6h3v3l-2 3H2l2-3H3Z" fill="currentColor"/>
        <path d="M9 6h3v3l-2 3H8l2-3H9Z" fill="currentColor"/>"#,
};

pub static SPLIT: Icon = Icon {
    name: "margen-split",
    view: 16.0,
    body: r#"<rect x="2.5" y="3.5" width="11" height="9" rx="1.5" stroke="currentColor"/>
        <path d="M8 3.5V12.5" stroke="currentColor"/>"#,
};

pub static PENCIL: Icon = Icon {
    name: "margen-pencil",
    view: 16.0,
    body: r#"<path d="M10.6 3.1a1.4 1.4 0 0 1 2 2L5.9 11.8l-2.7.7.7-2.7Z" stroke="currentColor" stroke-linejoin="round"/>
        <path d="m9.6 4.1 2 2" stroke="currentColor"/>"#,
};

pub static TRASH: Icon = Icon {
    name: "margen-trash",
    view: 16.0,
    body: r#"<path d="M2.8 4.4h10.4M6.3 4.4V3.2a.8.8 0 0 1 .8-.8h1.8a.8.8 0 0 1 .8.8v1.2M4.2 4.4l.6 8.3a1 1 0 0 0 1 .9h4.4a1 1 0 0 0 1-.9l.6-8.3" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

pub static SPARKLE: Icon = Icon {
    name: "margen-sparkle",
    view: 16.0,
    body: r#"<path d="M7 2.5 8.2 5.8l3.3 1.2-3.3 1.2L7 11.5 5.8 8.2 2.5 7l3.3-1.2Z" stroke="currentColor" stroke-linejoin="round"/>
        <path d="M12 9.8v3.4M10.3 11.5h3.4" stroke="currentColor" stroke-linecap="round"/>"#,
};

#[allow(dead_code, reason = "drawn by the AI panel views as they land")]
pub static BOT: Icon = Icon {
    name: "margen-bot",
    view: 16.0,
    body: r#"<rect x="2.8" y="5.2" width="10.4" height="7.8" rx="2" stroke="currentColor"/>
        <path d="M8 5.2V2.8M1.5 8.6v1.6M14.5 8.6v1.6M6 8.4v1.2M10 8.4v1.2" stroke="currentColor" stroke-linecap="round"/>
        <circle cx="8" cy="2.4" r=".6" fill="currentColor"/>"#,
};

#[allow(dead_code, reason = "drawn by the AI panel views as they land")]
pub static GRADUATION_CAP: Icon = Icon {
    name: "margen-graduation-cap",
    view: 16.0,
    body: r#"<path d="M1.8 6.3 8 3.2l6.2 3.1L8 9.4Z" stroke="currentColor" stroke-linejoin="round"/>
        <path d="M4.4 7.6v3.1c0 .9 1.6 2 3.6 2s3.6-1.1 3.6-2V7.6M14.2 6.3v3.6" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

#[allow(dead_code, reason = "drawn by the AI panel views as they land")]
pub static HISTORY: Icon = Icon {
    name: "margen-history",
    view: 16.0,
    body: r#"<path d="M2.6 8a5.4 5.4 0 1 0 1.6-3.8L2.6 5.8" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>
        <path d="M2.6 2.9v2.9h2.9M8 5.2V8l2 1.3" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

#[allow(dead_code, reason = "drawn by the AI panel views as they land")]
pub static SEND: Icon = Icon {
    name: "margen-send",
    view: 16.0,
    body: r#"<path d="M13.8 2.2 7 9M13.8 2.2 9.5 13.6 7 9 2.4 6.5Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

#[allow(dead_code, reason = "drawn by the AI panel views as they land")]
pub static DIFF: Icon = Icon {
    name: "margen-diff",
    view: 16.0,
    body: r#"<path d="M4.5 2.5v6M1.5 5.5h6M8.5 12h6" stroke="currentColor" stroke-linecap="round"/>
        <path d="M11.5 2.5v5.5" stroke="currentColor" stroke-linecap="round" stroke-dasharray="1.2 1.6"/>"#,
};

#[allow(dead_code, reason = "drawn by the AI panel views as they land")]
pub static WAND: Icon = Icon {
    name: "margen-wand",
    view: 16.0,
    body: r#"<path d="m2.5 13.5 7.8-7.8M9.2 4.6l2.2 2.2" stroke="currentColor" stroke-linecap="round"/>
        <path d="M11.5 1.8v1.8M10.6 2.7h1.8M13.6 5.6v1.6M12.8 6.4h1.6M6.4 2.2v1.4M5.7 2.9h1.4" stroke="currentColor" stroke-linecap="round"/>"#,
};

#[allow(dead_code, reason = "drawn by the AI panel views as they land")]
pub static AT_SIGN: Icon = Icon {
    name: "margen-at-sign",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="2.5" stroke="currentColor"/>
        <path d="M10.5 5.6V8.9a1.8 1.8 0 0 0 3.6 0V8a6.1 6.1 0 1 0-2.4 4.9" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

#[allow(dead_code, reason = "drawn by the AI panel views as they land")]
pub static LIGHTBULB: Icon = Icon {
    name: "margen-lightbulb",
    view: 16.0,
    body: r#"<path d="M5.9 10.4c0-1.1-.6-1.6-1.2-2.3A3.9 3.9 0 1 1 11.3 8c-.6.7-1.2 1.3-1.2 2.4Z" stroke="currentColor" stroke-linejoin="round"/>
        <path d="M6.1 12.4h3.8M6.9 14.3h2.2" stroke="currentColor" stroke-linecap="round"/>"#,
};

#[allow(dead_code, reason = "drawn by the AI panel views as they land")]
pub static COPY: Icon = Icon {
    name: "margen-copy",
    view: 16.0,
    body: r#"<rect x="5.5" y="5.5" width="8" height="8" rx="1.5" stroke="currentColor"/>
        <path d="M3.5 10.5h-.2a.8.8 0 0 1-.8-.8V3.3a.8.8 0 0 1 .8-.8h6.4a.8.8 0 0 1 .8.8v.2" stroke="currentColor" stroke-linecap="round"/>"#,
};

#[allow(dead_code, reason = "drawn by the AI panel views as they land")]
pub static REFRESH: Icon = Icon {
    name: "margen-refresh",
    view: 16.0,
    body: r#"<path d="M13.2 7.2A5.3 5.3 0 0 0 3.6 4.6L2.5 5.8M2.8 8.8a5.3 5.3 0 0 0 9.6 2.6l1.1-1.2" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>
        <path d="M2.5 2.8v3h3M13.5 13.2v-3h-3" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
