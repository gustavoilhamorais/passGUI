use crate::app_state::{AppState, EditorModal, ModalState};
use crate::ui::theme::Palette;
use crate::vault::filter_and_sort_entries;
use crate::worker::WorkerRequest;
use rune::tok::{radius, space, type_};
use rune::{El, ScrollSpec, col, el, row, text, text_input};

const WINDOW_ROWS: usize = 60;

pub fn list_pane(s: &AppState, p: Palette) -> El {
    let search_bar = row()
        .key("search-bar")
        .w_full()
        .h(34.0)
        .px(space::S2)
        .gap(space::S2)
        .center_y()
        .radius(radius::MD)
        .fill(p.input_bg)
        .border(1.0, p.border)
        .child(
            text_input(&s.search, type_::BODY)
                .key("search-input")
                .label("Search vault")
                .placeholder("Search vault... (Ctrl+K)", p.text_muted)
                .color(p.text)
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

    let toolbar = row()
        .key("list-toolbar")
        .w_full()
        .gap(space::S2)
        .center_y()
        .child(
            row()
                .key("new-entry-btn")
                .role("button")
                .label("New Entry")
                .h(30.0)
                .px(space::S3)
                .center()
                .radius(radius::MD)
                .fill(p.accent)
                .hover(p.accent_hover)
                .on_press(|s: &mut AppState| {
                    let modal = EditorModal::new_entry(s.selected_folder.as_deref());
                    s.modal = Some(ModalState::Editor(Box::new(modal)));
                })
                .child(text("+ New").font(type_::LABEL).color(p.accent_text)),
        )
        .child(
            row()
                .key("sort-btn")
                .role("button")
                .label("Sort Entries")
                .h(30.0)
                .px(space::S2)
                .center()
                .radius(radius::MD)
                .fill(p.card)
                .hover(p.card_hover)
                .border(1.0, p.border_subtle)
                .on_press(|s: &mut AppState| {
                    s.sort_mode = s.sort_mode.next();
                    s.rebuild_filter();
                })
                .child(
                    text(format!("Sort: {}", s.sort_mode.label()))
                        .font(type_::SECTION)
                        .color(p.text_secondary),
                ),
        )
        .child(
            row()
                .key("deep-search-btn")
                .role("button")
                .label("Deep Search")
                .h(30.0)
                .px(space::S2)
                .center()
                .radius(radius::MD)
                .fill(if s.deep_search_active {
                    p.accent_soft
                } else {
                    p.card
                })
                .hover(p.card_hover)
                .border(1.0, p.border_subtle)
                .on_press(|s: &mut AppState| {
                    let q = s.search.text.trim().to_owned();
                    if q.is_empty() {
                        s.set_toast("Type a query to run pass grep", false);
                    } else {
                        s.request(WorkerRequest::DeepSearch { query: q });
                    }
                })
                .child(
                    text("Grep")
                        .font(type_::SECTION)
                        .color(if s.deep_search_active {
                            p.accent
                        } else {
                            p.text_secondary
                        }),
                ),
        );

    let mut items_col = col().key("entry-items").w_full().gap(4.0);

    if s.deep_search_active {
        if s.deep_search_results.is_empty() {
            items_col = items_col.child(empty_list_msg("No deep search matches.", p));
        } else {
            for (idx, m) in s.deep_search_results.iter().take(WINDOW_ROWS).enumerate() {
                let path = m.path.clone();
                let is_selected = s.selected_path.as_deref() == Some(path.as_str());
                items_col = items_col.child(
                    col()
                        .key(format!("grep:{idx}:{}", m.path))
                        .role("button")
                        .label(format!("Open {}", m.path))
                        .w_full()
                        .px(space::S3)
                        .py(space::S2)
                        .gap(2.0)
                        .radius(radius::MD)
                        .fill(if is_selected { p.card_selected } else { p.card })
                        .hover(if is_selected { p.card_selected } else { p.card_hover })
                        .border(1.0, if is_selected { p.accent } else { p.border_subtle })
                        .on_press(move |s: &mut AppState| s.select_entry(path.clone()))
                        .child(text(&m.path).font(type_::LABEL).color(p.text))
                        .child(text(&m.snippet).font(type_::SECTION).color(p.text_muted)),
                );
            }
        }
    } else {
        let live_indices = filter_and_sort_entries(
            &s.entries,
            s.selected_folder.as_deref(),
            &s.search.text,
            s.sort_mode,
        );
        if live_indices.is_empty() {
            items_col = items_col.child(empty_list_msg("No entries match your filter.", p));
        } else {
            let total = live_indices.len();
            let start = s.list_scroll_start.min(total.saturating_sub(1));
            let end = (start + WINDOW_ROWS).min(total);

            if start > 0 {
                items_col = items_col.child(pager_btn("page-prev", "Show previous entries", p, |s| {
                    s.list_scroll_start = s.list_scroll_start.saturating_sub(WINDOW_ROWS);
                }));
            }

            for &entry_idx in &live_indices[start..end] {
            let entry = &s.entries[entry_idx];
            let is_selected = s.selected_path.as_deref() == Some(entry.path.as_str());
            let select_path = entry.path.clone();
            let copy_path = entry.path.clone();
            let initial = entry
                .name
                .chars()
                .next()
                .unwrap_or('?')
                .to_ascii_uppercase()
                .to_string();

            let avatar = el()
                .size(30.0, 30.0)
                .radius(radius::MD)
                .center()
                .fill(if is_selected { p.accent } else { p.accent_soft })
                .child(
                    text(initial)
                        .font(type_::LABEL)
                        .color(if is_selected { p.accent_text } else { p.accent }),
                );

            let row_card = row()
                .key(format!("entry:{}", entry.path))
                .role("button")
                .label(format!("Select {}", entry.path))
                .w_full()
                .px(space::S2)
                .py(space::S2)
                .gap(space::S2)
                .center_y()
                .radius(radius::MD)
                .fill(if is_selected { p.card_selected } else { p.card })
                .hover(if is_selected { p.card_selected } else { p.card_hover })
                .border(1.0, if is_selected { p.accent } else { p.border_subtle })
                .on_press(move |s: &mut AppState| s.select_entry(select_path.clone()))
                .child(avatar)
                .child(
                    col()
                        .grow(1.0)
                        .gap(1.0)
                        .child(text(&entry.name).font(type_::LABEL).color(p.text))
                        .child(
                            text(if entry.folder.is_empty() {
                                "root"
                            } else {
                                &entry.folder
                            })
                            .font(type_::SECTION)
                            .color(p.text_muted),
                        ),
                )
                .child(
                    row()
                        .key(format!("quick-copy:{}", entry.path))
                        .role("button")
                        .label(format!("Copy password for {}", entry.name))
                        .h(24.0)
                        .px(space::S2)
                        .center()
                        .radius(radius::SM)
                        .fill(p.input_bg)
                        .hover(p.accent_soft)
                        .border(1.0, p.border_subtle)
                        .on_press(move |s: &mut AppState| {
                            s.request(WorkerRequest::QuickCopyPassword {
                                path: copy_path.clone(),
                            });
                        })
                        .child(text("Copy").font(type_::SECTION).color(p.text_secondary)),
                );

            items_col = items_col.child(row_card);
        }

            if end < total {
                let remaining = total - end;
                items_col = items_col.child(pager_btn(
                    "page-next",
                    &format!("Show next ({remaining} more)"),
                    p,
                    move |s| {
                        s.list_scroll_start = (s.list_scroll_start + WINDOW_ROWS).min(total.saturating_sub(1));
                    },
                ));
            }
        }
    }

    col()
        .key("list-pane")
        .w(310.0)
        .h_full()
        .px(space::S3)
        .py(space::S3)
        .gap(space::S2)
        .fill(p.list_bg)
        .child(search_bar)
        .child(toolbar)
        .child(
            col()
                .key("entry-scroll")
                .w_full()
                .grow(1.0)
                .scroll(ScrollSpec::default())
                .child(items_col),
        )
}

fn empty_list_msg(msg: &str, p: Palette) -> El {
    el().w_full()
        .py(space::S6)
        .center()
        .child(text(msg).font(type_::BODY).color(p.text_muted))
}

fn pager_btn(
    key: &'static str,
    label: &str,
    p: Palette,
    f: impl Fn(&mut AppState) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label.to_owned())
        .w_full()
        .h(30.0)
        .center()
        .radius(radius::MD)
        .fill(p.accent_soft)
        .hover(p.card_selected)
        .on_press(f)
        .child(text(label.to_owned()).font(type_::SECTION).color(p.accent))
}
