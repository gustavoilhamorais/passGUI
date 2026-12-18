use crate::app_state::AppState;
use crate::ui::Layout;
use crate::ui::glyphs;
use crate::ui::kit::{self, RADIUS, RADIUS_LG};
use crate::ui::theme::{Palette, font};
use crate::vault::SortMode;
use crate::worker::WorkerRequest;
use rune::{
    Align, Color, Cursor, El, Icon, ScrollSpec, TextEdit, col, el, icon, row, text, text_input,
};

const WINDOW_ROWS: usize = 60;

pub fn list_pane(
    s: &AppState,
    p: Palette,
    live_indices: &[usize],
    layout: Layout,
    window_w: f32,
) -> El {
    let title = if s.deep_search_active {
        "Deep search".to_owned()
    } else {
        match &s.selected_folder {
            Some(f) => f.rsplit('/').next().unwrap_or(f).to_owned(),
            None => "All items".to_owned(),
        }
    };

    let shown = if s.deep_search_active {
        s.deep_search_results.len()
    } else {
        live_indices.len()
    };
    let subtitle = match (shown, s.deep_search_active) {
        (1, true) => "1 match".to_owned(),
        (n, true) => format!("{n} matches"),
        (1, false) => "1 item".to_owned(),
        (n, false) => format!("{n} items"),
    };

    let sort_label = match s.sort_mode {
        SortMode::NameAsc => "A–Z",
        SortMode::NameDesc => "Z–A",
        SortMode::RecentlyModified => "Recent",
    };

    let mut header = row()
        .key("list-header")
        .w_full()
        .h(52.0)
        .gap(8.0)
        .center_y();
    // Without the docked sidebar, its folders and tools slide in from here.
    if layout != Layout::Wide {
        header = header.child(
            kit::icon_button(
                "sidebar-toggle-btn",
                &glyphs::SIDEBAR,
                "Folders and tools",
                p,
            )
            .on_press(|s: &mut AppState| s.sidebar_open = true),
        );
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
        .child(
            row()
                .key("sort-btn")
                .role("button")
                .label(format!("Sort entries ({sort_label})"))
                .help("Change sort order")
                .h(28.0)
                .pl(7.0)
                .pr(9.0)
                .gap(5.0)
                .center()
                .radius(RADIUS)
                .hover_fill(p.ghost_hover)
                .press_fill(p.ghost_press)
                .cursor(Cursor::Pointer)
                .on_press(|s: &mut AppState| {
                    s.sort_mode = s.sort_mode.next();
                    s.list_scroll_start = 0;
                    s.rebuild_filter();
                })
                .child(icon(&glyphs::SORT, 15.0).color(p.text_muted))
                .child(text(sort_label).font(font::LABEL).color(p.text_secondary)),
        )
        // Deep search reads every value: the Orkestia Vault keeps them sealed.
        .children((!s.is_orkestia()).then(|| {
            let b = kit::icon_button(
                "deep-search-btn",
                &glyphs::GREP,
                "Search inside entries (pass grep)",
                p,
            );
            let b = if s.deep_search_active {
                b.fill(p.accent_soft)
            } else {
                b
            };
            b.on_press(|s: &mut AppState| {
                let q = s.search.text.trim().to_owned();
                if q.is_empty() {
                    s.set_toast("Type something to search inside entries", false);
                } else {
                    s.request_decrypt(WorkerRequest::DeepSearch { query: q });
                }
            })
        }));

    let search = search_field(&s.search, p);

    let mut items = col().key("entry-items").w_full().gap(2.0);

    if s.deep_search_active {
        items = items.child(deep_search_banner(s, p));
        if s.deep_search_results.is_empty() {
            items = items.child(empty_list(
                &glyphs::GREP,
                "No matches",
                "Nothing inside your entries matched that query.",
                p,
            ));
        } else {
            for (idx, m) in s.deep_search_results.iter().take(WINDOW_ROWS).enumerate() {
                let path = m.path.clone();
                let is_selected = s.selected_path.as_deref() == Some(path.as_str());
                let name = m.path.rsplit('/').next().unwrap_or(&m.path);
                items = items.child(
                    row_shell(format!("grep:{idx}:{}", m.path), is_selected, p)
                        .label(format!("Open {}", m.path))
                        .on_press(move |s: &mut AppState| s.select_entry(path.clone()))
                        .child(kit::avatar(name, 34.0, p))
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .child(
                                    text(m.path.clone())
                                        .font(font::BODY_STRONG)
                                        .color(p.text)
                                        .truncate(),
                                )
                                .child(
                                    text(m.snippet.clone())
                                        .font(font::MONO_SMALL)
                                        .color(p.text_muted)
                                        .truncate(),
                                ),
                        ),
                );
            }
        }
    } else if live_indices.is_empty() {
        items = items.child(if s.is_orkestia() && s.entries.is_empty() {
            orkestia_empty(s, p)
        } else if s.entries.is_empty() && s.store_missing() {
            // The onboarding was closed before a vault was set up, or the store moved away.
            empty_list(
                &glyphs::FOLDER,
                "No vault here",
                // The folder's path is in the status bar: a long one wouldn't fit here.
                "passGUI found no pass store in the folder below.",
                p,
            )
            .child(
                kit::button(
                    "list-setup-vault",
                    "Set up a vault",
                    Some(&glyphs::KEY),
                    kit::Tone::Primary,
                    p,
                )
                .on_press(|s: &mut AppState| s.open_onboarding(false)),
            )
        } else if s.entries.is_empty() {
            empty_list(
                &glyphs::LAYERS,
                "Your vault is empty",
                &format!(
                    "Create your first item with New item or {}.",
                    kit::shortcut_label('n')
                ),
                p,
            )
        } else {
            empty_list(
                &glyphs::SEARCH,
                "No matches",
                "Try another name, or search inside entries with pass grep.",
                p,
            )
        });
    } else {
        let total = live_indices.len();
        let start = s.list_scroll_start.min(total.saturating_sub(1));
        let end = (start + WINDOW_ROWS).min(total);

        if start > 0 {
            items = items.child(pager(
                "page-prev",
                &glyphs::CHEVRON_UP,
                &format!("Show previous {}", start.min(WINDOW_ROWS)),
                p,
                |s| s.list_scroll_start = s.list_scroll_start.saturating_sub(WINDOW_ROWS),
            ));
        }

        for &entry_idx in &live_indices[start..end] {
            let entry = &s.entries[entry_idx];
            let is_selected = s.selected_path.as_deref() == Some(entry.path.as_str());
            let select_path = entry.path.clone();
            let copy_path = entry.path.clone();
            let folder = if entry.folder.is_empty() {
                "Root".to_owned()
            } else {
                entry.folder.replace('/', " / ")
            };

            // A sealed vault releases no value to copy.
            let quick_copy_shown = !s.is_orkestia() || s.orkestia.releases_values;
            let quick_copy = kit::icon_button_sized(
                format!("quick-copy:{}", entry.path),
                &glyphs::COPY,
                &format!("Copy password for {}", entry.name),
                28.0,
                p,
            )
            .group_opacity(
                match (quick_copy_shown, is_selected) {
                    (false, _) => 0.0,
                    (true, true) => 1.0,
                    (true, false) => 0.0,
                },
                if quick_copy_shown { 1.0 } else { 0.0 },
            )
            .on_press(move |s: &mut AppState| {
                s.request_decrypt(WorkerRequest::QuickCopyPassword {
                    path: copy_path.clone(),
                });
            });

            items = items.child(
                row_shell(format!("entry:{}", entry.path), is_selected, p)
                    .label(format!("Select {}", entry.path))
                    .on_press(move |s: &mut AppState| s.select_entry(select_path.clone()))
                    .child(kit::avatar(&entry.name, 34.0, p))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(
                                text(entry.name.clone())
                                    .font(font::BODY_STRONG)
                                    .color(p.text)
                                    .truncate(),
                            )
                            .child(
                                text(folder)
                                    .font(font::CAPTION)
                                    .color(if is_selected {
                                        p.text_secondary
                                    } else {
                                        p.text_muted
                                    })
                                    .truncate(),
                            ),
                    )
                    .child(quick_copy),
            );
        }

        if end < total {
            let remaining = total - end;
            items = items.child(pager(
                "page-next",
                &glyphs::CHEVRON_DOWN,
                &format!("Show {} more", remaining.min(WINDOW_ROWS)),
                p,
                move |s| {
                    s.list_scroll_start =
                        (s.list_scroll_start + WINDOW_ROWS).min(total.saturating_sub(1));
                },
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

/// The Orkestia Vault's empty list: opening, why it didn't open, or nothing under the prefix.
fn orkestia_empty(s: &AppState, p: Palette) -> El {
    if s.orkestia.opening {
        return empty_list(
            &glyphs::VAULT,
            "Opening the Orkestia Vault…",
            "Listing the paths this API key can see.",
            p,
        );
    }
    if let Some(err) = &s.orkestia.error {
        return empty_list(&glyphs::ALERT, "The Orkestia Vault didn't open", err, p).child(
            kit::button(
                "list-orkestia-settings",
                "Connection settings",
                Some(&glyphs::SLIDERS),
                kit::Tone::Secondary,
                p,
            )
            .on_press(|s: &mut AppState| s.open_orkestia_dialog()),
        );
    }
    empty_list(
        &glyphs::VAULT,
        "No secrets here yet",
        &format!(
            "This API key sees no secrets{}. Create one with New item or {}.",
            s.orkestia
                .open
                .as_ref()
                .map(|o| o.conn.prefix.as_str())
                .filter(|p| !p.is_empty())
                .map(|p| format!(" under {p}/"))
                .unwrap_or_default(),
            kit::shortcut_label('n')
        ),
        p,
    )
}

fn search_field(edit: &TextEdit, p: Palette) -> El {
    let empty = edit.text.is_empty();
    let mut bar = row()
        .key("search-bar")
        .w_full()
        .h(36.0)
        .pl(11.0)
        .pr(6.0)
        .gap(8.0)
        .center_y()
        .radius(RADIUS)
        .fill(p.input_bg)
        .border(1.0, p.border)
        .hover_border(p.text_faint)
        .focus_within_ring(1.5, 0.0, p.accent)
        .cursor(Cursor::Text)
        .child(icon(&glyphs::SEARCH, 16.0).color(p.text_muted))
        .child(
            text_input(edit, font::BODY)
                .key("search-input")
                .label("Search vault")
                .placeholder("Search vault", p.text_faint)
                .color(p.text)
                .caret_color(p.accent)
                .selection_color(p.accent_soft)
                .no_focus_ring()
                .grow(1.0)
                .on_edit(|s: &mut AppState| &mut s.search)
                .on_submit(|s: &mut AppState, _tx| {
                    s.deep_search_active = false;
                    s.rebuild_filter();
                    if let Some(&first_idx) = s.filtered_indices.first()
                        && let Some(entry) = s.entries.get(first_idx)
                    {
                        let path = entry.path.clone();
                        s.select_entry(path);
                    }
                }),
        );
    bar = if empty {
        bar.child(kit::shortcut(&[kit::MOD, "K"], p))
    } else {
        bar.child(
            kit::icon_button_sized("search-clear-btn", &glyphs::CLOSE, "Clear search", 24.0, p)
                .on_press(|s: &mut AppState| {
                    s.search = TextEdit::new("");
                    s.list_scroll_start = 0;
                    s.rebuild_filter();
                }),
        )
    };
    bar
}

fn row_shell(key: String, selected: bool, p: Palette) -> El {
    let r = row()
        .key(key)
        .role("button")
        .checked(selected)
        .w_full()
        .h(54.0)
        .pl(10.0)
        .pr(8.0)
        .gap(12.0)
        .center_y()
        .radius(RADIUS_LG)
        .cursor(Cursor::Pointer)
        .hover_group();
    if selected {
        r.fill(p.card_selected)
    } else {
        r.fill(Color::TRANSPARENT).hover_fill(p.ghost_hover)
    }
}

fn deep_search_banner(s: &AppState, p: Palette) -> El {
    row()
        .key("deep-search-banner")
        .w_full()
        .mb(6.0)
        .pl(10.0)
        .pr(4.0)
        .py(4.0)
        .gap(8.0)
        .center_y()
        .radius(RADIUS)
        .fill(p.accent_soft)
        .child(icon(&glyphs::GREP, 15.0).color(p.accent_fg))
        .child(
            text(format!("pass grep “{}”", s.search.text.trim()))
                .font(font::LABEL)
                .color(p.text)
                .grow(1.0)
                .truncate(),
        )
        .child(
            kit::icon_button_sized(
                "deep-search-exit",
                &glyphs::CLOSE,
                "Exit deep search",
                26.0,
                p,
            )
            .on_press(|s: &mut AppState| {
                s.deep_search_active = false;
                s.rebuild_filter();
            }),
        )
}

fn empty_list(glyph: &'static Icon, title: &str, hint: &str, p: Palette) -> El {
    col()
        .key("list-empty")
        .w_full()
        .pt(48.0)
        .px(16.0)
        .gap(10.0)
        .items_center()
        .child(
            el().size(44.0, 44.0)
                .radius(RADIUS_LG)
                .center()
                .fill(p.card)
                .border(1.0, p.border_subtle)
                .child(icon(glyph, 20.0).color(p.text_muted)),
        )
        .child(text(title.to_owned()).font(font::HEADING).color(p.text))
        .child(
            text(hint.to_owned())
                .font(font::CAPTION)
                .color(p.text_muted)
                .wrap()
                .align(Align::Center)
                .max_w(220.0),
        )
}

fn pager(
    key: &'static str,
    glyph: &'static Icon,
    label: &str,
    p: Palette,
    f: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label.to_owned())
        .w_full()
        .h(32.0)
        .mt(4.0)
        .mb(4.0)
        .gap(6.0)
        .center()
        .radius(RADIUS)
        .border(1.0, p.border_subtle)
        .hover_fill(p.ghost_hover)
        .cursor(Cursor::Pointer)
        .on_press(f)
        .child(icon(glyph, 14.0).color(p.text_muted))
        .child(
            text(label.to_owned())
                .font(font::LABEL)
                .color(p.text_secondary),
        )
}
