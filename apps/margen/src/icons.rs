//! The small line icons the shell uses, drawn as inline SVG and tinted by `.color()`.
//!
//! Rune ships component glyphs (checks, chevrons, close) but no general icon catalog, so these
//! follow the 16-point, 1.25-stroke outline style of the reference.

use rune::Icon;

pub static SIDEBAR: Icon = Icon {
    name: "margen-sidebar",
    view: 16.0,
    body: r#"<rect x="2.5" y="3.5" width="11" height="9" rx="1.5" stroke="currentColor"/>
        <path d="M6.5 3.5V12.5" stroke="currentColor"/>
        <path d="M3.7 4.6h1.8v6.8H3.7Z" fill="currentColor"/>"#,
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

pub static GRAPH: Icon = Icon {
    name: "margen-graph",
    view: 16.0,
    body: r#"<circle cx="3.2" cy="3.2" r="1.6" stroke="currentColor"/>
        <circle cx="12.8" cy="3.2" r="1.6" stroke="currentColor"/>
        <circle cx="8" cy="12.8" r="1.6" stroke="currentColor"/>
        <path d="m4.5 4.3 2.7 7M11.5 4.3l-2.7 7M4.8 3.2h6.4" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub static LAYOUT_GRID: Icon = Icon {
    name: "margen-layout-grid",
    view: 16.0,
    body: r#"<rect x="2.5" y="2.5" width="4.6" height="4.6" rx="1" stroke="currentColor"/>
        <rect x="8.9" y="2.5" width="4.6" height="4.6" rx="1" stroke="currentColor"/>
        <rect x="2.5" y="8.9" width="4.6" height="4.6" rx="1" stroke="currentColor"/>
        <rect x="8.9" y="8.9" width="4.6" height="4.6" rx="1" stroke="currentColor"/>"#,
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
