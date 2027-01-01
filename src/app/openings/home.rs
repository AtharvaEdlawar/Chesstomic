use super::{HomeFilter, TrainerScreen, color_label, widgets::progress_ring, widgets::progress_ring_sized};
use crate::{
    app::{ReviewApp, board::piece_token, theme},
    opening_trainer::{OpeningLine, OpeningTree, POPULAR_OPENINGS},
};
use chess::{Color, Piece};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, relative, rgb,
};

struct HomeFamilyInfo {
    family: String,
    eco_min: String,
    line_count: usize,
    preview_moves: String,
    eco_group: char,
}

fn catalog_families(tree: &'static OpeningTree) -> &'static [HomeFamilyInfo] {
    static CATALOG: std::sync::OnceLock<Vec<HomeFamilyInfo>> = std::sync::OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut by_family: std::collections::BTreeMap<String, Vec<&'static OpeningLine>> =
            std::collections::BTreeMap::new();
        for line in &tree.lines {
            by_family.entry(line.family.clone()).or_default().push(line);
        }
        let mut out: Vec<HomeFamilyInfo> = by_family
            .into_iter()
            .map(|(family, lines)| {
                let eco_min = lines
                    .iter()
                    .map(|l| l.eco.as_str())
                    .min()
                    .unwrap_or("")
                    .to_string();
                let shortest = lines.iter().min_by_key(|l| l.san_moves.len());
                let preview_moves = shortest
                    .map(|l| format_move_preview(&l.san_moves, 4))
                    .unwrap_or_default();
                let eco_group = eco_min
                    .chars()
                    .next()
                    .map(|c| c.to_ascii_uppercase())
                    .unwrap_or('A');
                HomeFamilyInfo {
                    family,
                    eco_min,
                    line_count: lines.len(),
                    preview_moves,
                    eco_group,
                }
            })
            .collect();
        // Keep popular openings ranked first, then larger well-known repertoires.
        out.sort_by(|a, b| {
            let pop_rank = |name: &str| {
                POPULAR_OPENINGS
                    .iter()
                    .position(|&p| p == name)
                    .unwrap_or(usize::MAX)
            };
            pop_rank(&a.family)
                .cmp(&pop_rank(&b.family))
                .then_with(|| b.line_count.cmp(&a.line_count))
                .then_with(|| a.family.cmp(&b.family))
        });
        out
    })
}

fn format_move_preview(san_moves: &[String], max_plies: usize) -> String {
    let take = san_moves.len().min(max_plies);
    let mut parts = Vec::new();
    let mut i = 0;
    while i < take {
        let num = i / 2 + 1;
        if i + 1 < take {
            parts.push(format!("{num}. {} {}", san_moves[i], san_moves[i + 1]));
        } else {
            parts.push(format!("{num}. {}", san_moves[i]));
        }
        i += 2;
    }
    parts.join(" ")
}


impl ReviewApp {
    // -----------------------------------------------------------------------
    // Screen 1: Opening Trainer Home (full-width hub, 1-click access)
    // -----------------------------------------------------------------------
    pub(super) fn openings_home_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.openings.search_query.clone();
        let needle = query.trim().to_ascii_lowercase();
        let show_dropdown = self.openings.search_focused && !needle.is_empty();
        let search_results = if show_dropdown {
            self.openings.tree.search_families(&query, 7)
        } else {
            Vec::new()
        };

        let catalog = catalog_families(self.openings.tree);
        let started = self.openings.progress.started_families(self.openings.tree);
        let started_map: std::collections::HashMap<&str, &crate::opening_trainer::OpeningFamilySummary> =
            started.iter().map(|s| (s.family.as_str(), s)).collect();

        // Real aggregate stats across started openings & bundled catalog.
        let total_mastered: usize = started.iter().map(|s| s.completed).sum();
        let total_started_lines: usize = started.iter().map(|s| s.total).sum();
        let started_white = started
            .iter()
            .filter(|s| s.preferred_color == Color::White)
            .count();
        let started_black = started
            .iter()
            .filter(|s| s.preferred_color == Color::Black)
            .count();
        let total_catalog_lines = self.openings.tree.lines.len();
        let total_catalog_families = catalog.len();

        // 1. Header row with title on left + search bar with dropdown on right.
        let search_border = if self.openings.search_focused {
            theme::ACCENT
        } else {
            theme::CARD_BORDER
        };
        let has_query = !query.is_empty();

        let mut search_bar = div()
            .id("ot-home-search")
            .w_full()
            .px_4()
            .py(px(10.0))
            .rounded_xl()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(search_border))
            .flex()
            .items_center()
            .gap_3()
            .cursor_text()
            .on_click(cx.listener(|app, _, _, cx| {
                app.openings.search_focused = true;
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded_full()
                    .bg(rgb(theme::SAGE_SOFT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(piece_token(Piece::Knight, Color::Black, 18.0)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_sm()
                    .text_color(rgb(if has_query {
                        theme::TEXT_PRIMARY
                    } else {
                        theme::TEXT_MUTED
                    }))
                    .child(if self.openings.search_focused {
                        format!("{}|", if has_query { &query } else { "" })
                    } else if has_query {
                        query.clone()
                    } else {
                        "Search openings or ECO code (e.g. Sicilian, C50)…".into()
                    }),
            );
        if has_query {
            search_bar = search_bar.child(
                div()
                    .id("ot-home-search-clear")
                    .px_2()
                    .py(px(2.0))
                    .rounded_sm()
                    .text_sm()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .hover(|s| s.bg(rgb(theme::SURFACE_MUTED)))
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.openings.search_query.clear();
                        app.openings.search_focused = true;
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child("×"),
            );
        }

        let search_wrap = div()
            .flex_shrink_0()
            .w(px(420.0))
            .flex()
            .flex_col()
            .child(search_bar);

        let search_dropdown = show_dropdown.then(|| {
            let mut dropdown = div()
                .absolute()
                .top(px(76.0))
                .right(px(32.0))
                .w(px(420.0))
                .rounded_xl()
                .overflow_hidden()
                .bg(rgb(theme::CARD_BG))
                .border_1()
                .border_color(rgb(theme::CARD_BORDER))
                .shadow_lg()
                .occlude()
                .flex()
                .flex_col();
            if search_results.is_empty() {
                dropdown = dropdown.child(
                    div()
                        .px_4()
                        .py_3()
                        .text_sm()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("No matching openings found."),
                );
            } else {
                for (i, (family, eco, count)) in search_results.into_iter().enumerate() {
                    let color = self.openings.progress.preferred_color(&family);
                    let badge_text = if let Some(s) = started_map.get(family.as_str()) {
                        format!("{}/{} done", s.completed, s.total)
                    } else {
                        format!("{count} line{}", if count == 1 { "" } else { "s" })
                    };
                    let click_family = family.clone();
                    let mut row = div()
                        .id(SharedString::from(format!("ot-drop-{family}")))
                        .px_4()
                        .py(px(10.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .hover(|s| s.bg(rgb(theme::SAGE_SOFT)))
                        .cursor_pointer()
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            app.open_family_lesson(&click_family, cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px_2()
                                        .py(px(2.0))
                                        .rounded_sm()
                                        .bg(rgb(theme::ROW_ALT))
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::TEXT_SECONDARY))
                                        .child(eco),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::TEXT_PRIMARY))
                                        .child(family),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(format!("{} · {badge_text}", color_label(color))),
                        );
                    if i > 0 {
                        row = row.border_t_1().border_color(rgb(theme::CARD_DIVIDER));
                    }
                    dropdown = dropdown.child(row);
                }
            }
            dropdown
        });

        let header = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child("Opening Trainer"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child("Jump back into a repertoire or click any opening to start drilling."),
                    ),
            )
            .child(search_wrap);

        // 2. Compact KPI stats strip (real data from ProgressStore + bundled catalog).
        let stat_card = |label: &'static str, value: String, hint: String| {
            div()
                .flex_1()
                .min_w(px(190.0))
                .px_5()
                .py_4()
                .rounded_2xl()
                .bg(rgb(theme::CARD_BG))
                .border_1()
                .border_color(rgb(theme::CARD_BORDER))
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(label),
                )
                .child(
                    div()
                        .text_2xl()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child(value),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(hint),
                )
        };

        let mastered_pct = if total_started_lines == 0 {
            0
        } else {
            ((total_mastered as f32 / total_started_lines as f32) * 100.0).round() as usize
        };
        let stats_row = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap_4()
            .child(stat_card(
                "Lines mastered",
                if total_started_lines == 0 {
                    "0".into()
                } else {
                    format!("{total_mastered} / {total_started_lines}")
                },
                if total_started_lines == 0 {
                    "Complete 2 clean practice runs per line".into()
                } else {
                    format!("{mastered_pct}% of your active repertoires")
                },
            ))
            .child(stat_card(
                "Active openings",
                format!("{}", started.len()),
                format!("{started_white} White · {started_black} Black"),
            ))
            .child(stat_card(
                "Offline repertoire library",
                format!("{total_catalog_families}"),
                format!("{total_catalog_lines} variations bundled locally"),
            ));

        // 3. Hero "Up next — continue where you left off" banner (when user has started openings).
        let hero_card = started.first().map(|top| {
            let family = top.family.clone();
            let tree_family = family.clone();
            let toggle_family = family.clone();
            let pct = if top.total == 0 {
                0.0
            } else {
                top.completed as f32 / top.total as f32
            };
            let next_line = self.openings.tree.next_line_in_family(
                &family,
                None,
                top.preferred_color,
                &self.openings.progress,
            );
            let next_line_label = next_line
                .map(|l| format!("{} · {}", l.eco, l.variation))
                .unwrap_or_else(|| "Review variations".into());
            let next_moves = next_line
                .map(|l| format_move_preview(&l.san_moves, 6))
                .unwrap_or_default();

            div()
                .w_full()
                .px_6()
                .py_5()
                .rounded_2xl()
                .bg(rgb(theme::CARD_BG))
                .border_1()
                .border_color(rgb(theme::SAGE_SELECTED_BORDER))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_5()
                        .flex_1()
                        .min_w(px(260.0))
                        .child(progress_ring_sized(pct, 68.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .px_2()
                                                .py(px(2.0))
                                                .rounded_full()
                                                .bg(rgb(theme::SAGE_SOFT))
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(theme::ACCENT))
                                                .child("Up next"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(theme::TEXT_MUTED))
                                                .child(format!(
                                                    "{} · {} of {} lines mastered",
                                                    color_label(top.preferred_color),
                                                    top.completed,
                                                    top.total
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xl()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(rgb(theme::TEXT_PRIMARY))
                                        .child(family.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(theme::TEXT_SECONDARY))
                                        .child(format!("Next: {next_line_label}")),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(rgb(theme::TEXT_MUTED))
                                        .child(next_moves),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("ot-hero-switch-side")
                                .px_4()
                                .py(px(10.0))
                                .rounded_xl()
                                .bg(rgb(theme::ROW_ALT))
                                .border_1()
                                .border_color(rgb(theme::CARD_BORDER))
                                .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::TEXT_PRIMARY))
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.toggle_home_family_color(&toggle_family, cx);
                                }))
                                .child(piece_token(Piece::Pawn, top.preferred_color, 16.0))
                                .child(format!("Play {}", color_label(top.preferred_color))),
                        )
                        .child(
                            div()
                                .id("ot-hero-tree")
                                .px_4()
                                .py(px(10.0))
                                .rounded_xl()
                                .bg(rgb(theme::ROW_ALT))
                                .border_1()
                                .border_color(rgb(theme::CARD_BORDER))
                                .hover(|s| {
                                    s.bg(rgb(theme::SAGE_SOFT))
                                        .border_color(rgb(theme::SAGE_SELECTED_BORDER))
                                })
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::ACCENT))
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.open_opening_tree(&tree_family, TrainerScreen::Home, None, cx);
                                }))
                                .child("View Variations"),
                        )
                        .child(
                            div()
                                .id("ot-hero-continue")
                                .px_6()
                                .py(px(10.0))
                                .rounded_xl()
                                .bg(rgb(theme::ACCENT))
                                .hover(|s| s.bg(rgb(theme::ACCENT_HOVER)))
                                .text_sm()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb(theme::ACCENT_TEXT))
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.open_family_lesson(&family, cx);
                                }))
                                .child("Continue →"),
                        ),
                )
        });

        // 4. "Your progress" cards for all started openings (entire card is 1-click).
        let progress_section = (!started.is_empty()).then(|| {
            let mut grid = div().w_full().flex().flex_wrap().gap_4();
            for summary in &started {
                let family = summary.family.clone();
                let click_family = family.clone();
                let tree_family = family.clone();
                let toggle_family = family.clone();
                let pct = if summary.total == 0 {
                    0.0
                } else {
                    summary.completed as f32 / summary.total as f32
                };
                let next_var = self
                    .openings
                    .tree
                    .next_line_in_family(
                        &family,
                        None,
                        summary.preferred_color,
                        &self.openings.progress,
                    )
                    .map(|l| l.variation.clone())
                    .unwrap_or_default();
                let eco = catalog
                    .iter()
                    .find(|c| c.family == family)
                    .map(|c| c.eco_min.clone())
                    .unwrap_or_default();
                grid = grid.child(
                    div()
                        .id(SharedString::from(format!("ot-prog-card-{click_family}")))
                        .flex_1()
                        .min_w(px(300.0))
                        .max_w(px(460.0))
                        .p_4()
                        .rounded_2xl()
                        .bg(rgb(theme::CARD_BG))
                        .border_1()
                        .border_color(rgb(theme::CARD_BORDER))
                        .hover(|s| s.border_color(rgb(theme::SAGE_SELECTED_BORDER)))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.open_family_lesson(&click_family, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(progress_ring(pct))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_sm()
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(rgb(theme::TEXT_PRIMARY))
                                                        .child(family.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px_2()
                                                        .py(px(2.0))
                                                        .rounded_sm()
                                                        .bg(rgb(theme::ROW_ALT))
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(rgb(theme::TEXT_SECONDARY))
                                                        .child(eco),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(theme::TEXT_SECONDARY))
                                                .child(format!(
                                                    "{} of {} lines mastered",
                                                    summary.completed, summary.total
                                                )),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .text_color(rgb(theme::TEXT_MUTED))
                                                .child(format!("Next: {next_var}")),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(6.0))
                                .rounded_full()
                                .bg(rgb(theme::SURFACE_MUTED))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(pct.clamp(0.0, 1.0)))
                                        .rounded_full()
                                        .bg(rgb(theme::ACCENT)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("ot-prog-side-{toggle_family}")))
                                        .px_2()
                                        .py(px(4.0))
                                        .rounded_md()
                                        .bg(rgb(theme::ROW_ALT))
                                        .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgb(theme::TEXT_SECONDARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            cx.stop_propagation();
                                            app.toggle_home_family_color(&toggle_family, cx);
                                        }))
                                        .child(piece_token(
                                            Piece::Pawn,
                                            summary.preferred_color,
                                            14.0,
                                        ))
                                        .child(color_label(summary.preferred_color)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("ot-prog-tree-{tree_family}")))
                                                .px_2()
                                                .py(px(4.0))
                                                .rounded_md()
                                                .bg(rgb(theme::ROW_ALT))
                                                .hover(|s| s.bg(rgb(theme::SAGE_SOFT)))
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(rgb(theme::TEXT_SECONDARY))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |app, _, _, cx| {
                                                    cx.stop_propagation();
                                                    app.open_opening_tree(
                                                        &tree_family,
                                                        TrainerScreen::Home,
                                                        None,
                                                        cx,
                                                    );
                                                }))
                                                .child("View Variations"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(rgb(theme::ACCENT))
                                                .child("Continue →"),
                                        ),
                                ),
                        ),
                );
            }
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_base()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb(theme::TEXT_PRIMARY))
                                .child("Your progress"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child("Most recent first · click any card to resume"),
                        ),
                )
                .child(grid)
        });

        // 5. Browse & filter repertoire section (1-click filters, always populated).
        let active_filter = self.openings.home_filter;
        let filter_pill = |label: &'static str, filter: HomeFilter, id: &'static str| {
            let selected = active_filter == filter;
            div()
                .id(id)
                .px_3()
                .py(px(6.0))
                .rounded_full()
                .bg(rgb(if selected {
                    theme::ACCENT
                } else {
                    theme::CARD_BG
                }))
                .border_1()
                .border_color(rgb(if selected {
                    theme::ACCENT
                } else {
                    theme::CARD_BORDER
                }))
                .hover(|s| {
                    s.bg(rgb(if selected {
                        theme::ACCENT_HOVER
                    } else {
                        theme::SAGE_SOFT
                    }))
                })
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(if selected {
                    theme::ACCENT_TEXT
                } else {
                    theme::TEXT_SECONDARY
                }))
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.set_home_filter(filter, cx);
                }))
                .child(label)
        };

        let matching: Vec<&HomeFamilyInfo> = catalog
            .iter()
            .filter(|info| {
                if !needle.is_empty()
                    && !info.family.to_ascii_lowercase().contains(&needle)
                    && !info.eco_min.to_ascii_lowercase().contains(&needle)
                    && !info.preview_moves.to_ascii_lowercase().contains(&needle)
                {
                    return false;
                }
                let color = self.openings.progress.preferred_color(&info.family);
                match active_filter {
                    HomeFilter::All => true,
                    HomeFilter::White => color == Color::White,
                    HomeFilter::Black => color == Color::Black,
                    HomeFilter::Eco(ch) => info.eco_group == ch,
                }
            })
            .collect();

        let page_limit = if self.openings.home_show_all { 60 } else { 15 };
        let total_matches = matching.len();
        let shown = &matching[..total_matches.min(page_limit)];

        let mut browse_grid = div().w_full().flex().flex_wrap().gap_3();
        if shown.is_empty() {
            browse_grid = browse_grid.child(
                div()
                    .w_full()
                    .p_6()
                    .rounded_2xl()
                    .bg(rgb(theme::CARD_BG))
                    .border_1()
                    .border_color(rgb(theme::CARD_BORDER))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("No openings match the current filter."),
            );
        } else {
            for info in shown {
                let family = info.family.clone();
                let click_family = family.clone();
                let tree_family = family.clone();
                let color = self.openings.progress.preferred_color(&family);
                let started_info = started_map.get(family.as_str()).copied();
                let pct = started_info
                    .map(|s| {
                        if s.total == 0 {
                            0.0
                        } else {
                            s.completed as f32 / s.total as f32
                        }
                    })
                    .unwrap_or(0.0);

                let mut card = div()
                    .id(SharedString::from(format!("ot-browse-{family}")))
                    .flex_1()
                    .min_w(px(250.0))
                    .max_w(px(360.0))
                    .p_4()
                    .rounded_xl()
                    .bg(rgb(theme::CARD_BG))
                    .border_1()
                    .border_color(rgb(if started_info.is_some() {
                        theme::SAGE_SELECTED_BORDER
                    } else {
                        theme::CARD_BORDER
                    }))
                    .hover(|s| s.border_color(rgb(theme::ACCENT)))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.open_family_lesson(&click_family, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .min_w(px(0.0))
                                    .child(piece_token(Piece::Pawn, color, 18.0))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(rgb(theme::TEXT_PRIMARY))
                                            .child(family.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .bg(rgb(theme::ROW_ALT))
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .child(info.eco_min.clone()),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(info.preview_moves.clone()),
                    );

                if let Some(s) = started_info {
                    card = card.child(
                        div()
                            .w_full()
                            .h(px(4.0))
                            .rounded_full()
                            .bg(rgb(theme::SURFACE_MUTED))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(pct.clamp(0.0, 1.0)))
                                    .rounded_full()
                                    .bg(rgb(theme::ACCENT)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .child(format!("{}/{} mastered", s.completed, s.total)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("ot-browse-tree-{tree_family}")))
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::TEXT_SECONDARY))
                                            .hover(|s| s.text_color(rgb(theme::ACCENT)))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                cx.stop_propagation();
                                                app.open_opening_tree(
                                                    &tree_family,
                                                    TrainerScreen::Home,
                                                    None,
                                                    cx,
                                                );
                                            }))
                                            .child("View Variations"),
                                    )
                                    .child(
                                        div()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::ACCENT))
                                            .child("Resume →"),
                                    ),
                            ),
                    );
                } else {
                    card = card.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(format!(
                                        "{} · {} lines",
                                        color_label(color),
                                        info.line_count
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("ot-browse-tree-{tree_family}")))
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::TEXT_SECONDARY))
                                            .hover(|s| s.text_color(rgb(theme::ACCENT)))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                cx.stop_propagation();
                                                app.open_opening_tree(
                                                    &tree_family,
                                                    TrainerScreen::Home,
                                                    None,
                                                    cx,
                                                );
                                            }))
                                            .child("View Variations"),
                                    )
                                    .child(
                                        div()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::ACCENT))
                                            .child("Start →"),
                                    ),
                            ),
                    );
                }
                browse_grid = browse_grid.child(card);
            }
        }

        let mut browse_section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child(if !started.is_empty() {
                                        "Browse openings"
                                    } else {
                                        "Popular openings"
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(format!("({total_matches})")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(filter_pill("All", HomeFilter::All, "ot-flt-all"))
                            .child(filter_pill("White", HomeFilter::White, "ot-flt-w"))
                            .child(filter_pill("Black", HomeFilter::Black, "ot-flt-b"))
                            .child(filter_pill("A", HomeFilter::Eco('A'), "ot-flt-a"))
                            .child(filter_pill("B", HomeFilter::Eco('B'), "ot-flt-b-eco"))
                            .child(filter_pill("C", HomeFilter::Eco('C'), "ot-flt-c"))
                            .child(filter_pill("D", HomeFilter::Eco('D'), "ot-flt-d"))
                            .child(filter_pill("E", HomeFilter::Eco('E'), "ot-flt-e")),
                    ),
            )
            .child(browse_grid);

        if total_matches > 15 {
            let expanded = self.openings.home_show_all;
            browse_section = browse_section.child(
                div().w_full().flex().justify_center().pt_1().child(
                    div()
                        .id("ot-browse-toggle")
                        .px_5()
                        .py_2()
                        .rounded_full()
                        .bg(rgb(theme::CARD_BG))
                        .border_1()
                        .border_color(rgb(theme::CARD_BORDER))
                        .hover(|s| s.bg(rgb(theme::SAGE_SOFT)))
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.openings.home_show_all = !app.openings.home_show_all;
                            cx.notify();
                        }))
                        .child(if expanded {
                            "Show fewer".to_string()
                        } else {
                            format!("Show more ({} more)", (total_matches - 15).min(45))
                        }),
                ),
            );
        }

        let mut page = div()
            .id("ot-home-page")
            .relative()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .h_full()
            .overflow_y_scroll()
            .px_8()
            .py_6()
            .flex()
            .flex_col()
            .gap_6()
            .on_click(cx.listener(|app, _, _, cx| {
                if app.openings.search_focused {
                    app.openings.search_focused = false;
                    cx.notify();
                }
            }))
            .child(header)
            .child(stats_row);

        if let Some(hero) = hero_card {
            page = page.child(hero);
        }
        if let Some(prog) = progress_section {
            page = page.child(prog);
        }
        page = page.child(browse_section);
        if let Some(dd) = search_dropdown {
            page = page.child(dd);
        }
        page
    }

}
