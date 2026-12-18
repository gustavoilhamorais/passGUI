//! passGUI's hand-drawn interface icons: 24-unit grid, 1.8-unit round strokes, tinted with the
//! element's colour (`currentColor`).

use rune::Icon;

macro_rules! glyph {
    ($ident:ident, $name:literal, $body:literal) => {
        pub static $ident: Icon = Icon {
            name: concat!("passgui-", $name),
            view: 24.0,
            body: concat!(
                r#"<g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g>"
            ),
        };
    };
}

glyph!(
    SEARCH,
    "search",
    r#"<circle cx="11" cy="11" r="6.5"/><path d="M20 20l-4.25-4.25"/>"#
);
glyph!(PLUS, "plus", r#"<path d="M12 5v14M5 12h14"/>"#);
glyph!(
    CLOSE,
    "close",
    r#"<path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/>"#
);
glyph!(CHECK, "check", r#"<path d="M5 12.5l4.5 4.5L19 7.5"/>"#);
glyph!(CHEVRON_UP, "chevron-up", r#"<path d="M6 15l6-6 6 6"/>"#);
glyph!(CHEVRON_DOWN, "chevron-down", r#"<path d="M6 9l6 6 6-6"/>"#);
glyph!(
    CHEVRON_RIGHT,
    "chevron-right",
    r#"<path d="M9 6l6 6-6 6"/>"#
);
glyph!(
    CHEVRON_LEFT,
    "chevron-left",
    r#"<path d="M15 6l-6 6 6 6"/>"#
);
glyph!(
    SIDEBAR,
    "sidebar",
    r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2.5"/><path d="M9.5 4.5v15M5.75 8.5h1.5M5.75 11.5h1.5"/>"#
);
glyph!(
    COPY,
    "copy",
    r#"<rect x="8.5" y="8.5" width="11.5" height="11.5" rx="2.5"/><path d="M15.5 8.5V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v7.5a2 2 0 0 0 2 2h2.5"/>"#
);
glyph!(
    EYE,
    "eye",
    r#"<path d="M2.5 12C4.5 8 8 5.5 12 5.5S19.5 8 21.5 12C19.5 16 16 18.5 12 18.5S4.5 16 2.5 12Z"/><circle cx="12" cy="12" r="3"/>"#
);
glyph!(
    EYE_OFF,
    "eye-off",
    r#"<path d="M3.5 3.5l17 17"/><path d="M10.2 5.7A9 9 0 0 1 12 5.5c4 0 7.5 2.5 9.5 6.5a14 14 0 0 1-2.4 3.3M6.6 7C4.9 8.2 3.5 9.9 2.5 12c2 4 5.5 6.5 9.5 6.5 1.7 0 3.3-.45 4.7-1.3"/><path d="M9.9 9.9a3 3 0 0 0 4.2 4.2"/>"#
);
glyph!(
    PENCIL,
    "pencil",
    r#"<path d="M15.8 4.7a2.3 2.3 0 0 1 3.3 3.3L8.5 18.6 4 20l1.4-4.5Z"/><path d="M13.8 6.7l3.5 3.5"/>"#
);
glyph!(
    FOLDER,
    "folder",
    r#"<path d="M3.5 7v10.5a2 2 0 0 0 2 2h13a2 2 0 0 0 2-2V9.5a2 2 0 0 0-2-2h-6.2L10.5 5H5.5a2 2 0 0 0-2 2Z"/>"#
);
glyph!(
    FOLDER_MOVE,
    "folder-move",
    r#"<path d="M3.5 7v10.5a2 2 0 0 0 2 2h13a2 2 0 0 0 2-2V9.5a2 2 0 0 0-2-2h-6.2L10.5 5H5.5a2 2 0 0 0-2 2Z"/><path d="M9 13.5h6M13 11.25l2.25 2.25L13 15.75"/>"#
);
glyph!(
    DUPLICATE,
    "duplicate",
    r#"<rect x="8.5" y="8.5" width="11.5" height="11.5" rx="2.5"/><path d="M14.25 11.75v5M11.75 14.25h5"/><path d="M15.5 8.5V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v7.5a2 2 0 0 0 2 2h2.5"/>"#
);
glyph!(
    CODE,
    "code",
    r#"<path d="M8.5 7.5L4 12l4.5 4.5M15.5 7.5L20 12l-4.5 4.5M13.5 5l-3 14"/>"#
);
glyph!(
    ROWS,
    "rows",
    r#"<rect x="3.5" y="4.5" width="17" height="15" rx="2.5"/><path d="M3.5 9.5h17M3.5 14.5h17"/>"#
);
glyph!(
    TRASH,
    "trash",
    r#"<path d="M4 7h16M9.5 7V5.2c0-.95.75-1.7 1.7-1.7h1.6c.95 0 1.7.75 1.7 1.7V7M6 7l.85 11.1A2 2 0 0 0 8.85 20h6.3a2 2 0 0 0 2-1.9L18 7M10 11v5M14 11v5"/>"#
);
glyph!(
    LOCK,
    "lock",
    r#"<rect x="4.75" y="10.5" width="14.5" height="10" rx="2.5"/><path d="M8.25 10.5V7.75a3.75 3.75 0 0 1 7.5 0v2.75M12 14.5v2"/>"#
);
glyph!(
    SLIDERS,
    "sliders",
    r#"<path d="M4 7h8.5M17.5 7H20M4 17h2.5M11.5 17H20"/><circle cx="15" cy="7" r="2.5"/><circle cx="9" cy="17" r="2.5"/>"#
);
glyph!(
    DICE,
    "dice",
    r#"<rect x="4" y="4" width="16" height="16" rx="4"/><path stroke-width="2.6" d="M8.75 8.75h.01M15.25 8.75h.01M12 12h.01M8.75 15.25h.01M15.25 15.25h.01"/>"#
);
glyph!(
    REFRESH,
    "refresh",
    r#"<path d="M19.5 11A7.5 7.5 0 0 0 6.2 7.2L4.5 9M4.5 4.5V9H9M4.5 13a7.5 7.5 0 0 0 13.3 3.8l1.7-1.8M19.5 19.5V15H15"/>"#
);
glyph!(
    LAYERS,
    "layers",
    r#"<path d="M12 3.75l8.25 4.25L12 12.25 3.75 8Z"/><path d="M3.75 12.1L12 16.35l8.25-4.25"/><path d="M3.75 16.1L12 20.35l8.25-4.25"/>"#
);
glyph!(
    BRANCH,
    "branch",
    r#"<circle cx="6.75" cy="5.75" r="2.25"/><circle cx="6.75" cy="18.25" r="2.25"/><circle cx="17.25" cy="7.75" r="2.25"/><path d="M6.75 8v8M17.25 10c0 3.5-2.5 4.25-5.25 4.5-2.6.25-4.5 1-5.25 2"/>"#
);
glyph!(
    PULL,
    "pull",
    r#"<path d="M12 4v11M7.5 10.5L12 15l4.5-4.5M5 19.5h14"/>"#
);
glyph!(
    PUSH,
    "push",
    r#"<path d="M12 20V9M7.5 13.5L12 9l4.5 4.5M5 4.5h14"/>"#
);
glyph!(
    SORT,
    "sort",
    r#"<path d="M7.5 4.5v15M4 16l3.5 3.5L11 16M16.5 19.5v-15M13 8l3.5-3.5L20 8"/>"#
);
glyph!(
    GREP,
    "grep",
    r#"<path d="M19 10.5V8.5L14 3.5H7a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h3.5"/><path d="M14 3.5v5h5"/><circle cx="15.5" cy="15.5" r="3"/><path d="M17.75 17.75L20.5 20.5"/>"#
);
glyph!(
    GLOBE,
    "globe",
    r#"<circle cx="12" cy="12" r="8.5"/><path d="M3.5 12h17M12 3.5c2.25 2.4 3.4 5.2 3.4 8.5s-1.15 6.1-3.4 8.5c-2.25-2.4-3.4-5.2-3.4-8.5S9.75 5.9 12 3.5Z"/>"#
);
glyph!(
    USER,
    "user",
    r#"<circle cx="12" cy="8.5" r="3.75"/><path d="M4.75 20c.9-3.6 3.8-5.75 7.25-5.75s6.35 2.15 7.25 5.75"/>"#
);
glyph!(
    KEY,
    "key",
    r#"<circle cx="8" cy="15.5" r="4.25"/><path d="M11 12.5l8.5-8.5M15.75 7.75l2.75 2.75M18.25 5.25l2 2"/>"#
);
glyph!(
    TIMER,
    "timer",
    r#"<circle cx="12" cy="13" r="7.5"/><path d="M12 9.25V13l2.5 1.75M9.5 2.75h5"/>"#
);
// The Orkestia Vault: a safe with its dial and hinges.
glyph!(
    VAULT,
    "vault",
    r#"<rect x="3.75" y="4.5" width="16.5" height="15" rx="2.5"/><circle cx="12.5" cy="12" r="3.25"/><path d="M12.5 8.75v1.1M12.5 14.15v1.1M9.25 12h1.1M14.65 12h1.1M3.75 8.5H2.75M3.75 15.5H2.75M7.5 20.5v1M17.5 20.5v1"/>"#
);
glyph!(
    SHIELD,
    "shield",
    r#"<path d="M12 3.5l7 2.75v5.25c0 4.4-2.9 7.8-7 9-4.1-1.2-7-4.6-7-9V6.25Z"/><path d="M9 12l2.1 2.1L15.25 10"/>"#
);
glyph!(
    NOTE,
    "note",
    r#"<path d="M14 3.5H7a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8.5Z"/><path d="M14 3.5v5h5M8.75 13h6.5M8.75 16.5h4.5"/>"#
);
glyph!(
    CARD,
    "card",
    r#"<rect x="3" y="5.5" width="18" height="13" rx="2.5"/><path d="M3 10h18M6.75 14.75h3.5"/>"#
);
glyph!(
    TERMINAL,
    "terminal",
    r#"<rect x="3" y="4.5" width="18" height="15" rx="2.5"/><path d="M7 9.5l3 2.5-3 2.5M12.5 15h4.5"/>"#
);
glyph!(
    HASH,
    "hash",
    r#"<path d="M5 9h14M5 15h14M10.5 4l-2 16M15.5 4l-2 16"/>"#
);
glyph!(
    CLIPBOARD,
    "clipboard",
    r#"<path d="M9 5H7a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V7a2 2 0 0 0-2-2h-2"/><rect x="9" y="3" width="6" height="4" rx="1.25"/>"#
);
glyph!(MINUS, "minus", r#"<path d="M5.5 12h13"/>"#);
glyph!(
    ALERT,
    "alert",
    r#"<circle cx="12" cy="12" r="8.5"/><path d="M12 7.75v5M12 16.25h.01"/>"#
);
glyph!(
    SUN,
    "sun",
    r#"<circle cx="12" cy="12" r="3.75"/><path d="M12 2.75v2M12 19.25v2M2.75 12h2M19.25 12h2M5.45 5.45l1.4 1.4M17.15 17.15l1.4 1.4M5.45 18.55l1.4-1.4M17.15 6.85l1.4-1.4"/>"#
);
glyph!(
    MOON,
    "moon",
    r#"<path d="M19.5 14.6A8 8 0 0 1 9.4 4.5a8 8 0 1 0 10.1 10.1Z"/>"#
);
glyph!(
    MONITOR,
    "monitor",
    r#"<rect x="3" y="4" width="18" height="12.5" rx="2.25"/><path d="M8.5 20h7M12 16.5V20"/>"#
);
