use super::{
    HomeFilter, TrainerScreen, YourOpeningsSort, YourOpeningsTab, color_label,
    widgets::{progress_ring, progress_ring_on_dark},
};
use crate::{
    app::{ReviewApp, board::piece_token, theme},
    opening_trainer::{OpeningFamilySummary, OpeningLine, OpeningTree, POPULAR_OPENINGS},
};
use chess::{Color, Piece};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, relative, rgb,
};
use std::collections::{BTreeMap, HashMap};

const MILESTONE_TARGETS: [usize; 10] = [5, 10, 25, 50, 100, 150, 250, 500, 750, 1000];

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
        let mut by_family: BTreeMap<String, Vec<&'static OpeningLine>> = BTreeMap::new();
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

fn format_with_commas(n: usize) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

fn milestone_stats(mastered: usize) -> (usize, usize) {
    let earned = MILESTONE_TARGETS.iter().filter(|&&t| mastered >= t).count();
    let next_target = MILESTONE_TARGETS
        .iter()
        .copied()
        .find(|&t| t > mastered)
        .unwrap_or(((mastered / 500) + 1) * 500);
    (earned, next_target)
}

/// Arranges cards into uniform 4-column rows, padding the final row with empty spacers
/// so cards never stretch unevenly across orphan rows.
fn grid_rows_of_4(cards: Vec<AnyElement>) -> Vec<AnyElement> {
    let mut rows = Vec::new();
    let mut iter = cards.into_iter();
    loop {
        let mut row_items: Vec<AnyElement> = iter.by_ref().take(4).collect();
        if row_items.is_empty() {
            break;
        }
        while row_items.len() < 4 {
            row_items.push(div().flex_1().min_w(px(0.0)).into_any_element());
        }
        rows.push(
            div()
                .w_full()
                .flex()
                .items_stretch()
                .gap_3()
                .children(row_items)
                .into_any_element(),
        );
    }
    rows
}

impl ReviewApp {
    // -----------------------------------------------------------------------
    // Screen 1: Opening Trainer Home (matched to target Forest/Cream mockup)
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
        let eco_by_family: HashMap<&str, &str> = catalog
            .iter()
            .map(|c| (c.family.as_str(), c.eco_min.as_str()))
            .collect();
        let started = self.openings.progress.started_families(self.openings.tree);
        let started_map: HashMap<&str, &OpeningFamilySummary> =
            started.iter().map(|s| (s.family.as_str(), s)).collect();

        // Real aggregate stats.
        let total_mastered: usize = started.iter().map(|s| s.completed).sum();
        let total_started_lines: usize = started.iter().map(|s| s.total).sum();
        let total_catalog_families = catalog.len();
        let mastered_pct = if total_started_lines == 0 {
            0.0
        } else {
            total_mastered as f32 / total_started_lines as f32
        };
        let (milestones_earned, next_milestone_target) = milestone_stats(total_mastered);
        let milestone_frac = if next_milestone_target == 0 {
            0.0
        } else {
            (total_mastered as f32 / next_milestone_target as f32).clamp(0.0, 1.0)
        };

        // 1. Header row: title/subtitle on left, search pill on right.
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
                    .text_xs()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("⌕"),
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

        let search_dropdown = show_dropdown.then(|| {
            let mut dropdown = div()
                .absolute()
                .top(px(74.0))
                .right(px(32.0))
                .w(px(400.0))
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
                            .child("Build, train and master your opening repertoire."),
                    ),
            )
            .child(div().flex_shrink_0().w(px(380.0)).child(search_bar));

        // 2. Top 2-column band: Deep Forest Hero Card (left) + Your Progress Card (right).
        let (hero_family, hero_color, hero_completed, hero_total, hero_started) =
            if let Some(top) = started.first() {
                (
                    top.family.clone(),
                    top.preferred_color,
                    top.completed,
                    top.total,
                    true,
                )
            } else {
                let fallback = POPULAR_OPENINGS[0].to_string();
                let count = self.openings.tree.lines_in_family(&fallback).len();
                let color = self.openings.progress.preferred_color(&fallback);
                (fallback, color, 0, count, false)
            };
        let hero_pct = if hero_total == 0 {
            0.0
        } else {
            hero_completed as f32 / hero_total as f32
        };
        let hero_next_line = self.openings.tree.next_line_in_family(
            &hero_family,
            None,
            hero_color,
            &self.openings.progress,
        );
        let hero_next_label = hero_next_line
            .map(|l| format!("Next: {} · {}", l.eco, l.variation))
            .unwrap_or_else(|| "Review your mastered variations".into());
        let hero_moves = hero_next_line
            .map(|l| format_move_preview(&l.san_moves, 6))
            .unwrap_or_default();
        let hero_continue_fam = hero_family.clone();
        let hero_toggle_fam = hero_family.clone();
        let hero_tree_fam = hero_family.clone();

        let hero_card = div()
            .relative()
            .flex_1()
            .min_w(px(440.0))
            .overflow_hidden()
            .p_5()
            .rounded_2xl()
            .bg(rgb(0x133829))
            .border_1()
            .border_color(rgb(0x1e4d3a))
            .flex()
            .flex_col()
            .justify_between()
            .gap_4()
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(progress_ring_on_dark(hero_pct, 78.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div().flex().child(
                                    div()
                                        .px(px(9.0))
                                        .py(px(2.0))
                                        .rounded_full()
                                        .bg(rgb(0x23523e))
                                        .border_1()
                                        .border_color(rgb(0x3a6e56))
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(0xd4ebd2))
                                        .child(if hero_started {
                                            "▸ Continue Learning"
                                        } else {
                                            "▸ Start Learning"
                                        }),
                                ),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xl()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme::SIDEBAR_TEXT))
                                    .child(hero_family),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(0xc7dacb))
                                    .child(hero_next_label),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(0x9fb8a7))
                                    .child(hero_moves),
                            ),
                    ),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .id("ot-hero-continue")
                            .flex_grow(1.5)
                            .flex_shrink(1.0)
                            .flex_basis(px(0.0))
                            .h(px(40.0))
                            .px_5()
                            .rounded_xl()
                            .bg(rgb(theme::CARD_BG))
                            .border_1()
                            .border_color(rgb(0xe8e2d5))
                            .hover(|s| s.bg(rgb(0xf0ebe1)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .text_sm()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.open_family_lesson(&hero_continue_fam, cx);
                            }))
                            .child(if hero_started {
                                "▸ Continue Training"
                            } else {
                                "▸ Start Training"
                            })
                            .child("→"),
                    )
                    .child(
                        div()
                            .id("ot-hero-switch-side")
                            .flex_1()
                            .min_w(px(0.0))
                            .h(px(40.0))
                            .px_4()
                            .rounded_xl()
                            .bg(rgb(0x1a4432))
                            .border_1()
                            .border_color(rgb(0x5c8c75))
                            .hover(|s| s.bg(rgb(0x245640)).border_color(rgb(0x83b49b)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::SIDEBAR_TEXT))
                            .cursor_pointer()
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.toggle_home_family_color(&hero_toggle_fam, cx);
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .w(px(11.0))
                                    .h(px(11.0))
                                    .rounded_full()
                                    .bg(rgb(if hero_color == Color::White {
                                        theme::SIDEBAR_TEXT
                                    } else {
                                        0x0d2119
                                    }))
                                    .border_1()
                                    .border_color(rgb(0xc7dacb)),
                            )
                            .child(format!("Play {}", color_label(hero_color))),
                    )
                    .child(
                        div()
                            .id("ot-hero-tree")
                            .flex_1()
                            .min_w(px(0.0))
                            .h(px(40.0))
                            .px_4()
                            .rounded_xl()
                            .bg(rgb(0x1a4432))
                            .border_1()
                            .border_color(rgb(0x5c8c75))
                            .hover(|s| s.bg(rgb(0x245640)).border_color(rgb(0x83b49b)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::SIDEBAR_TEXT))
                            .cursor_pointer()
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.open_opening_tree(&hero_tree_fam, TrainerScreen::Home, None, cx);
                            }))
                            .child("View Variations"),
                    ),
            );

        let kpi_col = |value: String, label: &'static str| {
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.0))
                .child(
                    div()
                        .text_lg()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child(value),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(label),
                )
        };

        let progress_summary_card = div()
            .flex_shrink_0()
            .w(px(396.0))
            .p_4()
            .rounded_2xl()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
            .flex()
            .flex_col()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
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
                                    .child("Your Progress"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child(format!(
                                        "{} / {} lines",
                                        format_with_commas(total_mastered),
                                        format_with_commas(total_started_lines)
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(8.0))
                            .rounded_full()
                            .bg(rgb(theme::SURFACE_MUTED))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(mastered_pct.clamp(0.0, 1.0)))
                                    .rounded_full()
                                    .bg(rgb(theme::ACCENT)),
                            ),
                    )
                    .child(
                        div().w_full().flex().justify_end().child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(format!(
                                    "{}% completed",
                                    (mastered_pct * 100.0).round() as usize
                                )),
                        ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .child(kpi_col(format!("{}", started.len()), "Active openings"))
                    .child(div().w(px(1.0)).h(px(34.0)).bg(rgb(theme::CARD_DIVIDER)))
                    .child(kpi_col(format!("{total_catalog_families}"), "In repertoire"))
                    .child(div().w(px(1.0)).h(px(34.0)).bg(rgb(theme::CARD_DIVIDER)))
                    .child(kpi_col(format!("{milestones_earned}"), "Milestones")),
            )
            .child(
                div()
                    .w_full()
                    .px_4()
                    .py_3()
                    .rounded_xl()
                    .bg(rgb(0xf9f3e2))
                    .border_1()
                    .border_color(rgb(0xebe0bf))
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded_full()
                            .bg(rgb(0xf2d992))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(0x8a5f12))
                            .child("★"),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child("Next Milestone"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .child(format!("Master {next_milestone_target} lines")),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(40.0))
                            .h(px(7.0))
                            .rounded_full()
                            .bg(rgb(0xe8e0c7))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(milestone_frac))
                                    .rounded_full()
                                    .bg(rgb(theme::ACCENT)),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(format!("{total_mastered} / {next_milestone_target}")),
                    ),
            );

        let top_band = div()
            .w_full()
            .flex()
            .items_stretch()
            .gap_4()
            .child(hero_card)
            .child(progress_summary_card);

        // 3. "Your Openings" section with Active / To Review / Completed tabs, Sort, and crisp 4-col grid.
        let is_to_review = |s: &OpeningFamilySummary| {
            self.openings
                .tree
                .lines_in_family(&s.family)
                .into_iter()
                .any(|l| {
                    let p = self.openings.progress.get(&l.id, s.preferred_color);
                    !p.completed && (p.total_runs > 0 || p.clean_streak > 0 || p.mistakes_total > 0)
                })
        };
        let active_count = started
            .iter()
            .filter(|s| s.total == 0 || s.completed < s.total)
            .count();
        let review_count = started.iter().filter(|s| is_to_review(s)).count();
        let completed_count = started
            .iter()
            .filter(|s| s.total > 0 && s.completed == s.total)
            .count();

        let active_tab = self.openings.your_openings_tab;
        let tab_pill = |label: String, tab: YourOpeningsTab, id: &'static str| {
            let selected = active_tab == tab;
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
                    app.set_your_openings_tab(tab, cx);
                }))
                .child(label)
        };

        let sort_label = match self.openings.your_openings_sort {
            YourOpeningsSort::MostRecent => "Sort: Most Recent ▾",
            YourOpeningsSort::Progress => "Sort: Progress ▾",
            YourOpeningsSort::Alphabetical => "Sort: A–Z ▾",
        };

        let your_openings_section = (!started.is_empty()).then(|| {
            let mut filtered: Vec<&OpeningFamilySummary> = started
                .iter()
                .filter(|s| match active_tab {
                    YourOpeningsTab::Active => s.total == 0 || s.completed < s.total,
                    YourOpeningsTab::ToReview => is_to_review(s),
                    YourOpeningsTab::Completed => s.total > 0 && s.completed == s.total,
                })
                .collect();

            match self.openings.your_openings_sort {
                YourOpeningsSort::MostRecent => {}
                YourOpeningsSort::Progress => filtered.sort_by(|a, b| {
                    let pa = if a.total == 0 {
                        0.0
                    } else {
                        a.completed as f32 / a.total as f32
                    };
                    let pb = if b.total == 0 {
                        0.0
                    } else {
                        b.completed as f32 / b.total as f32
                    };
                    pb.total_cmp(&pa).then_with(|| a.family.cmp(&b.family))
                }),
                YourOpeningsSort::Alphabetical => filtered.sort_by(|a, b| a.family.cmp(&b.family)),
            }

            let cards: Vec<AnyElement> = filtered
                .into_iter()
                .map(|summary| {
                    let family = summary.family.clone();
                    let click_family = family.clone();
                    let tree_family = family.clone();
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
                    let eco = eco_by_family
                        .get(family.as_str())
                        .copied()
                        .unwrap_or("")
                        .to_string();

                    div()
                        .id(SharedString::from(format!("ot-yo-card-{click_family}")))
                        .flex_1()
                        .min_w(px(0.0))
                        .p(px(14.0))
                        .rounded_xl()
                        .bg(rgb(theme::CARD_BG))
                        .border_1()
                        .border_color(rgb(theme::CARD_BORDER))
                        .hover(|s| s.border_color(rgb(theme::SAGE_SELECTED_BORDER)))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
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
                                                        .child(family),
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
                                .h(px(5.0))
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
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("ot-yo-tree-{tree_family}")))
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .h(px(30.0))
                                        .px_2()
                                        .rounded_lg()
                                        .bg(rgb(theme::ROW_ALT))
                                        .border_1()
                                        .border_color(rgb(theme::CARD_BORDER))
                                        .hover(|s| {
                                            s.bg(rgb(theme::SAGE_SOFT))
                                                .border_color(rgb(theme::SAGE_SELECTED_BORDER))
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::TEXT_PRIMARY))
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
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .h(px(30.0))
                                        .px_2()
                                        .rounded_lg()
                                        .bg(rgb(theme::ACCENT))
                                        .border_1()
                                        .border_color(rgb(theme::ACCENT))
                                        .hover(|s| {
                                            s.bg(rgb(theme::ACCENT_HOVER))
                                                .border_color(rgb(theme::ACCENT_HOVER))
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::ACCENT_TEXT))
                                        .child("Continue →"),
                                ),
                        )
                        .into_any_element()
                })
                .collect();

            let mut body = div().w_full().flex().flex_col().gap_3();
            if cards.is_empty() {
                body = body.child(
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
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("No openings in this tab yet."),
                );
            } else {
                body = body.children(grid_rows_of_4(cards));
            }

            div()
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
                                .flex_wrap()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(rgb(theme::TEXT_PRIMARY))
                                        .child("Your Openings"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(tab_pill(
                                            format!("Active ({active_count})"),
                                            YourOpeningsTab::Active,
                                            "ot-yo-tab-active",
                                        ))
                                        .child(tab_pill(
                                            format!("To Review ({review_count})"),
                                            YourOpeningsTab::ToReview,
                                            "ot-yo-tab-review",
                                        ))
                                        .child(tab_pill(
                                            format!("Completed ({completed_count})"),
                                            YourOpeningsTab::Completed,
                                            "ot-yo-tab-completed",
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .id("ot-yo-sort")
                                .px_3()
                                .py(px(6.0))
                                .rounded_lg()
                                .bg(rgb(theme::CARD_BG))
                                .border_1()
                                .border_color(rgb(theme::CARD_BORDER))
                                .hover(|s| s.bg(rgb(theme::ROW_ALT)))
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .cursor_pointer()
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.cycle_your_openings_sort(cx);
                                }))
                                .child(sort_label),
                        ),
                )
                .child(body)
        });

        // 4. "Browse Openings" section — clean uniform 4-column cards, zero text collision.
        let active_filter = self.openings.home_filter;
        let filter_pill = |label: &'static str, filter: HomeFilter, id: &'static str| {
            let selected = active_filter == filter;
            div()
                .id(id)
                .px_3()
                .py(px(5.0))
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

        let page_limit = if self.openings.home_show_all { 60 } else { 12 };
        let total_matches = matching.len();
        let shown = &matching[..total_matches.min(page_limit)];

        let browse_cards: Vec<AnyElement> = shown
            .iter()
            .map(|info| {
                let family = info.family.clone();
                let click_family = family.clone();
                let color = self.openings.progress.preferred_color(&family);
                let is_started = started_map.contains_key(family.as_str());

                div()
                    .id(SharedString::from(format!("ot-browse-{family}")))
                    .flex_1()
                    .min_w(px(0.0))
                    .px_4()
                    .py_3()
                    .rounded_xl()
                    .bg(rgb(theme::CARD_BG))
                    .border_1()
                    .border_color(rgb(if is_started {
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
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(piece_token(Piece::Knight, color, 17.0))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(rgb(theme::TEXT_PRIMARY))
                                            .child(family),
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
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child(info.preview_moves.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .child("→"),
                            ),
                    )
                    .into_any_element()
            })
            .collect();

        let mut browse_body = div().w_full().flex().flex_col().gap_3();
        if browse_cards.is_empty() {
            browse_body = browse_body.child(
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
            browse_body = browse_body.children(grid_rows_of_4(browse_cards));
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
                                    .child("Browse Openings"),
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
            .child(browse_body);

        if total_matches > 12 {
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
                            format!("Show more ({} more)", (total_matches - 12).min(48))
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
            .px_6()
            .py_4()
            .flex()
            .flex_col()
            .gap_4()
            .on_click(cx.listener(|app, _, _, cx| {
                if app.openings.search_focused {
                    app.openings.search_focused = false;
                    cx.notify();
                }
            }))
            .child(header)
            .child(top_band);

        if let Some(yo) = your_openings_section {
            page = page.child(yo);
        }
        page = page.child(browse_section);
        if let Some(dd) = search_dropdown {
            page = page.child(dd);
        }
        page
    }
}
