//! The paths the API key sees: name, description, version and last change.

use super::callout;
use crate::app_state::AppState;
use crate::orkestia::client;
use crate::ui::Layout;
use crate::ui::glyphs;
use crate::ui::kit::{self, Tone};
use crate::ui::list_pane::{
    Search, empty_list, pager, row_shell, search_field, sidebar_toggle, sort_button,
};
use crate::ui::theme::{Palette, font};
use rune::{El, ScrollSpec, TextEdit, col, row, text};

const WINDOW_ROWS: usize = 60;

pub fn list_pane(s: &AppState, p: Palette, layout: Layout, window_w: f32) -> El {
    let vault = &s.orkestia;
    let visible = vault.visible();
    let title = match &vault.folder {
        Some(f) => f.rsplit('/').next().unwrap_or(f).to_owned(),
        None => "All secrets".to_owned(),
    };
    let subtitle = if vault.refreshing {
        "Refreshing…".to_owned()
    } else {
        match visible.len() {
            1 => "1 secret".to_owned(),
            n => format!("{n} secrets"),
        }
    };

    let mut header = row()
        .key("list-header")
        .w_full()
        .h(52.0)
        .gap(8.0)
        .center_y();
    if layout != Layout::Wide {
        header = header.child(sidebar_toggle(p));
    }
    let header = header
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(text(title).font(font::TITLE).color(p.text).truncate())
                .child(text(subtitle).font(font::CAPTION).color(p.text_muted)),
        )
        .child(sort_button(vault.sort, p).on_press(|s: &mut AppState| {
            s.orkestia.sort = s.orkestia.sort.next();
            s.orkestia.scroll_start = 0;
        }))
        .child(
            kit::icon_button(
                "orkestia-list-refresh",
                &glyphs::REFRESH,
                "Refresh the list",
                p,
            )
            .on_press(|s: &mut AppState| s.orkestia_refresh()),
        );

    let search = search_field(
        &vault.search,
        Search {
            placeholder: "Search paths and descriptions",
            accessor: |s| &mut s.orkestia.search,
            submit: |s| {
                if let Some(&first) = s.orkestia.visible().first() {
                    let path = s.orkestia.secrets[first].path.clone();
                    s.orkestia_select(path);
                }
            },
            clear: |s| {
                s.orkestia.search = TextEdit::new("");
                s.orkestia.scroll_start = 0;
            },
        },
        p,
    );

    let mut items = col().key("entry-items").w_full().gap(2.0);
    if vault.opening {
        items = items.child(empty_list(
            &glyphs::VAULT,
            "Opening the vault…",
            "Listing the paths this API key can see.",
            p,
        ));
    } else if let Some(err) = &vault.error {
        items = items.child(
            empty_list(&glyphs::ALERT, "The vault didn't open", err, p).child(
                kit::button(
                    "list-orkestia-settings",
                    "Connection settings",
                    Some(&glyphs::SLIDERS),
                    Tone::Secondary,
                    p,
                )
                .on_press(|s: &mut AppState| s.open_orkestia_dialog()),
            ),
        );
    } else if vault.secrets.is_empty() {
        let under = vault
            .open
            .as_ref()
            .map(|o| o.conn.prefix.as_str())
            .filter(|prefix| !prefix.is_empty())
            .map(|prefix| format!(" under {prefix}/"))
            .unwrap_or_default();
        items = items.child(
            empty_list(
                &glyphs::VAULT,
                "No secrets yet",
                &format!("This API key sees no secrets{under}."),
                p,
            )
            .child(
                kit::button(
                    "list-new-secret",
                    "New secret",
                    Some(&glyphs::PLUS),
                    Tone::Primary,
                    p,
                )
                .on_press(|s: &mut AppState| s.orkestia_new_secret()),
            ),
        );
    } else if visible.is_empty() {
        items = items.child(empty_list(
            &glyphs::SEARCH,
            "No matches",
            "No path or description here matches.",
            p,
        ));
    } else {
        let total = visible.len();
        let start = vault.scroll_start.min(total - 1);
        let end = (start + WINDOW_ROWS).min(total);
        if start > 0 {
            items = items.child(pager(
                "page-prev",
                &glyphs::CHEVRON_UP,
                &format!("Show previous {}", start.min(WINDOW_ROWS)),
                p,
                |s| s.orkestia.scroll_start = s.orkestia.scroll_start.saturating_sub(WINDOW_ROWS),
            ));
        }
        for &i in &visible[start..end] {
            items = items.child(secret_row(s, i, p));
        }
        if end < total {
            items = items.child(pager(
                "page-next",
                &glyphs::CHEVRON_DOWN,
                &format!("Show {} more", (total - end).min(WINDOW_ROWS)),
                p,
                move |s| {
                    s.orkestia.scroll_start =
                        (s.orkestia.scroll_start + WINDOW_ROWS).min(total - 1);
                },
            ));
        }
        if vault.capped() {
            items = items.child(callout(
                "orkestia-capped",
                &glyphs::ALERT,
                p.warning,
                p.warning_soft,
                &format!("Only the first {} are listed", client::MAX_LIST),
                Some("Connect with a folder to narrow what's listed.".to_owned()),
                p,
            ));
        }
    }

    let pane = col().key("list-pane");
    let pane = match layout.list_width(window_w) {
        Some(w) => pane.w(w),
        None => pane.grow(1.0).min_w(0.0),
    };
    pane.h_full()
        .px(12.0)
        .pt(8.0)
        .gap(8.0)
        .fill(p.list_bg)
        .border_sides([0.0, 1.0, 0.0, 0.0], p.border_subtle)
        .child(header)
        .child(search)
        .child(
            col()
                .key("entry-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .pt(4.0)
                .pb(12.0)
                .scroll(ScrollSpec::default())
                .child(items),
        )
}

fn secret_row(s: &AppState, i: usize, p: Palette) -> El {
    let secret = &s.orkestia.secrets[i];
    let (folder, name) = match secret.path.rsplit_once('/') {
        Some((f, n)) => (f.replace('/', " / "), n),
        None => ("Root".to_owned(), secret.path.as_str()),
    };
    let selected = s.orkestia.selected.as_deref() == Some(secret.path.as_str());
    let path = secret.path.clone();
    let about = if secret.description.is_empty() {
        folder
    } else {
        secret.description.clone()
    };
    let muted = if selected {
        p.text_secondary
    } else {
        p.text_muted
    };
    row_shell(format!("secret:{}", secret.path), selected, p)
        .label(format!("Select {}", secret.path))
        .on_press(move |s: &mut AppState| s.orkestia_select(path.clone()))
        .child(kit::avatar(name, 34.0, p))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(name.to_owned())
                        .font(font::BODY_STRONG)
                        .color(p.text)
                        .truncate(),
                )
                .child(text(about).font(font::CAPTION).color(muted).truncate()),
        )
        .child(
            col()
                .gap(2.0)
                .items_end()
                .child(
                    text(format!("v{}", secret.version))
                        .font(font::COUNT)
                        .color(muted),
                )
                .children((secret.updated_unix > 0).then(|| {
                    text(client::date_of(secret.updated_unix))
                        .font(font::CAPTION)
                        .color(p.text_faint)
                })),
        )
}
