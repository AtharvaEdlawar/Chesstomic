use super::{ReviewApp, board::piece_token, move_label_icon, move_label_square_color, theme};
use crate::{engine, game, move_labels::MoveLabel};
use chess::{BoardStatus, Color, Piece};
use gpui::{
    Animation, AnimationExt, Bounds, Context, InteractiveElement, IntoElement, ParentElement,
    PathBuilder, Pixels, StatefulInteractiveElement, Styled, Window, canvas, div, ease_in_out,
    point, px, relative, rgb, rgba,
};
use std::time::Duration;

struct MoveListEntry {
    id: String,
    position_ref: crate::variations::PositionRef,
    text: String,
    move_number: String,
    depth: usize,
    delete_root: Option<usize>,
}

impl ReviewApp {
    pub(super) fn summary_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (labels, _, _) = self.move_review_data();
        let mut content = div()
            .id("review-summary-content")
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .px_3()
            .py_3();

        if !self.pgn_loaded {
            content = content.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .px_4()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Import a PGN to begin."),
                    )
                    .child(
                        self.action_button("Open PGN", "empty-open-pgn", cx, |app, cx| {
                            app.open_pgn(cx)
                        }),
                    )
                    .child(
                        self.action_button("Paste PGN", "empty-paste-pgn", cx, |app, cx| {
                            app.paste_pgn(cx)
                        }),
                    ),
            );
        } else {
            content = content.child(self.summary_players());
            if let Some((completed, total)) = self.analysis_progress {
                content = content.child(self.summary_progress(completed, total));
            } else if self.has_game_analysis {
                content = content
                    .child(self.evaluation_graph(&labels, cx))
                    .child(self.summary_accuracy())
                    .child(self.summary_categories(&labels));
            } else {
                content = content.child(self.analysis_button(cx));
                if let Some(error) = &self.analysis_error {
                    content = content.child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(rgb(theme::ERROR_BG))
                            .text_xs()
                            .text_color(rgb(theme::ERROR_TEXT))
                            .child(error.clone()),
                    );
                }
            }
        }

        let mut panel = div()
            .h_full()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .rounded_lg()
            .overflow_hidden()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
            .child(
                div()
                    .flex_shrink_0()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(rgb(theme::CARD_DIVIDER))
                    .text_sm()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .child("Game Review"),
            )
            .child(content);

        if self.pgn_loaded && self.has_game_analysis {
            panel = panel.child(
                div()
                    .id("start-review-footer")
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(rgb(theme::CARD_DIVIDER))
                    .bg(rgb(theme::ROW_ALT))
                    .child(
                        self.action_button("Start Review", "start-review", cx, |app, cx| {
                            app.review_mode = true;
                            app.navigate_to(1.min(app.game.moves.len()), cx);
                            cx.notify();
                        }),
                    ),
            );
        }
        panel
    }

    fn summary_players(&self) -> impl IntoElement {
        div()
            .flex()
            .gap_2()
            .child(self.player_name_box("White", &self.game.white))
            .child(self.player_name_box("Black", &self.game.black))
    }

    fn player_name_box(&self, side: &str, name: &str) -> impl IntoElement {
        div()
            .flex_1()
            .min_w(px(0.0))
            .px_3()
            .py_2()
            .rounded_md()
            .bg(rgb(theme::ROW_ALT))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(side.to_string()),
            )
            .child(
                div()
                    .mt_1()
                    .truncate()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .child(name.to_string()),
            )
    }

    fn summary_progress(&self, completed: usize, total: usize) -> impl IntoElement {
        let fraction = if total == 0 {
            0.0
        } else {
            completed as f32 / total as f32
        };
        div()
            .px_3()
            .py_3()
            .rounded_md()
            .bg(rgb(theme::ROW_ALT))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_sm()
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child("Analyzing game")
                    .child(format!("{completed}/{total}")),
            )
            .child(
                div()
                    .h(px(7.0))
                    .w_full()
                    .rounded_full()
                    .bg(rgb(theme::SURFACE_MUTED))
                    .child(
                        div()
                            .h_full()
                            .w(relative(fraction))
                            .rounded_full()
                            .bg(rgb(theme::ACCENT)),
                    ),
            )
    }

    fn summary_accuracy(&self) -> impl IntoElement {
        let Some(accuracy) = self.accuracy else {
            return div().into_any_element();
        };
        div()
            .flex()
            .gap_2()
            .child(self.accuracy_box("White", accuracy.white))
            .child(self.accuracy_box("Black", accuracy.black))
            .into_any_element()
    }

    fn accuracy_box(&self, side: &str, value: f64) -> impl IntoElement {
        div()
            .flex_1()
            .px_3()
            .py_3()
            .rounded_md()
            .bg(rgb(theme::SAGE_SOFT))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child(format!("{side} accuracy")),
            )
            .child(
                div()
                    .mt_1()
                    .text_2xl()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .child(format!("{value:.1}%")),
            )
    }

    fn summary_categories(&self, labels: &[Option<MoveLabel>]) -> impl IntoElement {
        let mut rows = div().flex().flex_col();
        for label in MoveLabel::ALL {
            let (white, black) = self.category_counts(label, labels);
            rows = rows.child(
                div()
                    .w_full()
                    .px_2()
                    .py(px(5.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(rgb(theme::CARD_DIVIDER))
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(move_label_name(label)),
                    )
                    .child(
                        div()
                            .w(px(22.0))
                            .text_right()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(white.to_string()),
                    )
                    .child(move_label_icon(label, 16.0))
                    .child(
                        div()
                            .w(px(22.0))
                            .text_right()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(black.to_string()),
                    ),
            );
        }
        rows
    }

    fn category_counts(&self, label: MoveLabel, labels: &[Option<MoveLabel>]) -> (usize, usize) {
        let mut counts = [0usize; 2];
        for (index, move_label) in labels.iter().enumerate() {
            if *move_label != Some(label) {
                continue;
            }
            counts[usize::from(self.game.positions[index].side_to_move() == Color::Black)] += 1;
        }
        (counts[0], counts[1])
    }

    fn evaluation_graph(
        &self,
        labels: &[Option<MoveLabel>],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let values = self
            .analysis
            .iter()
            .map(|entry| entry.as_ref().map(compressed_eval_unit))
            .collect::<Vec<_>>();
        let total_plies = values.len().saturating_sub(1);
        let points = values.clone();
        let marks = labels
            .iter()
            .enumerate()
            .filter_map(|(index, label)| {
                matches!(
                    label,
                    Some(MoveLabel::Inaccuracy | MoveLabel::Mistake | MoveLabel::Blunder)
                )
                .then_some((index + 1, label.map(move_label_square_color)))
            })
            .collect::<Vec<_>>();
        let graph_marks = marks.clone();
        let graph = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                paint_evaluation_graph(bounds, window, &points, &graph_marks);
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let mut hit_targets = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0();
        for index in 0..values.len() {
            let (start, end) = eval_graph_hit_range(index, total_plies);
            hit_targets = hit_targets.child(
                div()
                    .id(format!("evaluation-position-{index}"))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(start))
                    .w(relative((end - start).max(0.0)))
                    .cursor_pointer()
                    .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                        if *hovered {
                            if app.hovered_eval_ply != Some(index) {
                                app.hovered_eval_ply = Some(index);
                                cx.notify();
                            }
                        } else if app.hovered_eval_ply == Some(index) {
                            app.hovered_eval_ply = None;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.navigate_to(index.min(app.game.moves.len()), cx);
                    })),
            );
        }

        let header_score = self
            .hovered_eval_ply
            .and_then(|ply| {
                self.analysis
                    .get(ply)
                    .and_then(Option::as_ref)
                    .map(|a| (ply, real_eval_label(a)))
            })
            .map(|(ply, label)| {
                if ply == 0 {
                    format!("Start · {label}")
                } else {
                    format!("Move {} · {label}", (ply + 1) / 2)
                }
            });

        let ticks = x_axis_move_ticks(total_plies);
        let x_axis = if total_plies > 0 {
            let mut axis = div().relative().w_full().h(px(14.0));
            for (ply, label) in ticks {
                let frac = eval_graph_x_frac(ply, total_plies);
                axis = axis.child(
                    div()
                        .absolute()
                        .top_0()
                        .left(relative(frac))
                        .ml(px(if frac > 0.9 { -14.0 } else { -4.0 }))
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(label),
                );
            }
            axis.into_any_element()
        } else {
            div().into_any_element()
        };

        div()
            .w_full()
            .h(px(172.0))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child("White advantage"),
                    )
                    .child(if let Some(tip) = header_score {
                        div()
                            .px_2()
                            .py(px(1.0))
                            .rounded_sm()
                            .bg(rgb(theme::ROW_ALT))
                            .border_1()
                            .border_color(rgb(theme::CARD_BORDER))
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(tip)
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    }),
            )
            .child(
                div()
                    .id("evaluation-graph")
                    .relative()
                    .flex_1()
                    .min_h(px(0.0))
                    .rounded_md()
                    .overflow_hidden()
                    .bg(rgb(theme::GRAPH_BG))
                    .child(graph)
                    .child(hit_targets),
            )
            .child(x_axis)
    }

    pub(super) fn review_panel(
        &self,
        move_label: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .gap_3()
            .child(self.engine_panel(cx))
            .child(self.moves_panel(move_label, cx))
    }

    fn move_list_entries(&self) -> Vec<MoveListEntry> {
        fn append_branches(
            app: &ReviewApp,
            parent: crate::variations::PositionRef,
            depth: usize,
            initial_fullmove: usize,
            starts_black: bool,
            entries: &mut Vec<MoveListEntry>,
        ) {
            let parent_board = match parent {
                crate::variations::PositionRef::Mainline(ply) => app.game.positions[ply],
                crate::variations::PositionRef::Variation(id) => {
                    let Some(node) = app.variations.node(id) else {
                        return;
                    };
                    node.board
                }
            };
            let parent_ply = match parent {
                crate::variations::PositionRef::Mainline(ply) => ply,
                crate::variations::PositionRef::Variation(id) => {
                    let Some((root, path)) = app.variations.path_ids_from_mainline(id) else {
                        return;
                    };
                    root + path.len()
                }
            };
            for (id, mv) in app.variations.moves_from(parent) {
                let absolute_ply = parent_ply + 1;
                let move_number =
                    initial_fullmove + (absolute_ply - 1 + usize::from(starts_black)) / 2;
                let prefix = if parent_board.side_to_move() == Color::White {
                    format!("{move_number}.")
                } else {
                    format!("{move_number}...")
                };
                entries.push(MoveListEntry {
                    id: format!("v{id}"),
                    position_ref: crate::variations::PositionRef::Variation(id),
                    text: crate::game::san_for_move(&parent_board, mv),
                    move_number: prefix,
                    depth,
                    delete_root: Some(id),
                });
                append_branches(
                    app,
                    crate::variations::PositionRef::Variation(id),
                    depth + 1,
                    initial_fullmove,
                    starts_black,
                    entries,
                );
            }
        }

        let initial_fullmove = self.game.positions[0]
            .to_string()
            .split_whitespace()
            .nth(5)
            .and_then(|value| value.parse().ok())
            .unwrap_or(1);
        let starts_black = self.game.positions[0].side_to_move() == Color::Black;
        let mut entries = Vec::new();
        append_branches(
            self,
            crate::variations::PositionRef::Mainline(0),
            1,
            initial_fullmove,
            starts_black,
            &mut entries,
        );
        for (index, _) in self.game.moves.iter().enumerate() {
            let absolute_ply = index + 1;
            let move_number = initial_fullmove + (absolute_ply - 1 + usize::from(starts_black)) / 2;
            let prefix = if self.game.positions[index].side_to_move() == Color::White {
                format!("{move_number}.")
            } else {
                format!("{move_number}...")
            };
            entries.push(MoveListEntry {
                id: format!("m{absolute_ply}"),
                position_ref: crate::variations::PositionRef::Mainline(absolute_ply),
                text: self.game.san_moves[index].clone(),
                move_number: prefix,
                depth: 0,
                delete_root: None,
            });
            append_branches(
                self,
                crate::variations::PositionRef::Mainline(absolute_ply),
                1,
                initial_fullmove,
                starts_black,
                &mut entries,
            );
        }
        entries
    }

    fn analysis_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((label, disabled)) = analysis_button_state(
            self.pgn_loaded,
            self.analysis_progress,
            self.has_game_analysis,
            self.analysis_error.is_some(),
        ) else {
            return div().into_any_element();
        };
        let mut button = div()
            .id("analyze-game")
            .w_full()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(rgb(if disabled {
                theme::SURFACE_MUTED
            } else {
                theme::ACCENT
            }))
            .text_color(rgb(if disabled {
                theme::TEXT_SECONDARY
            } else {
                theme::ACCENT_TEXT
            }))
            .text_sm()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(label);
        if !disabled {
            button = button
                .hover(|style| style.bg(rgb(theme::ACCENT_HOVER)))
                .cursor_pointer()
                .on_click(cx.listener(|app, _, _, cx| app.analyze_game(cx)));
        }
        button.into_any_element()
    }

    pub(super) fn sidebar(&self, sidebar_width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let on_dashboard = self.active_page == super::AppPage::Dashboard;
        let on_analysis = self.active_page == super::AppPage::Analysis;
        let on_openings = self.active_page == super::AppPage::Openings;
        let engine_ready = self.engine_path.is_some();

        let top = div()
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_1()
                    .pb_3()
                    .border_b_1()
                    .border_color(rgb(theme::SIDEBAR_BORDER))
                    .child(piece_token(Piece::Knight, Color::White, 26.0))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::SIDEBAR_TEXT))
                            .child("ChessTomic"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(self.sidebar_button(
                        "Dashboard",
                        "nav-dashboard",
                        on_dashboard,
                        cx,
                        |app, cx| {
                            app.active_page = super::AppPage::Dashboard;
                            app.drag_source = None;
                            app.drag_start_position = None;
                            app.drag_position = None;
                            app.refresh_dashboard_cached_analyses();
                            cx.notify();
                        },
                    ))
                    .child(self.sidebar_button(
                        "Analysis",
                        "nav-analysis",
                        on_analysis,
                        cx,
                        |app, cx| {
                            app.active_page = super::AppPage::Analysis;
                            app.drag_source = None;
                            app.drag_start_position = None;
                            app.drag_position = None;
                            app.dashboard.input_focused = false;
                            app.openings.search_focused = false;
                            if app.live_analysis_enabled {
                                app.start_live_analysis(cx);
                            }
                            cx.notify();
                        },
                    ))
                    .child(self.sidebar_button(
                        "Opening Trainer",
                        "nav-openings",
                        on_openings,
                        cx,
                        |app, cx| {
                            app.active_page = super::AppPage::Openings;
                            app.drag_source = None;
                            app.drag_start_position = None;
                            app.drag_position = None;
                            app.dashboard.input_focused = false;
                            cx.notify();
                        },
                    )),
            );

        let engine_footer = div()
            .id("sidebar-engine-status")
            .px_3()
            .py_2()
            .rounded_lg()
            .bg(rgb(theme::SIDEBAR_HOVER))
            .border_1()
            .border_color(rgb(theme::SIDEBAR_BORDER))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::SIDEBAR_ACTIVE)))
            .on_click(cx.listener(|app, _, _, cx| app.choose_engine(cx)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w(px(0.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::SIDEBAR_TEXT))
                            .truncate()
                            .child("Engine (Stockfish)"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::SIDEBAR_MUTED))
                            .child(if engine_ready { "Ready" } else { "Not found" }),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(8.0))
                    .h(px(8.0))
                    .rounded_full()
                    .bg(rgb(if engine_ready { 0x62b86d } else { 0xd9756c })),
            );

        div()
            .flex_shrink_0()
            .w(px(sidebar_width))
            .h_full()
            .px_4()
            .py_5()
            .flex()
            .flex_col()
            .justify_between()
            .bg(rgb(theme::SIDEBAR_BG))
            .border_r_1()
            .border_color(rgb(theme::SIDEBAR_BORDER))
            .child(top)
            .child(engine_footer)
    }

    pub(super) fn analysis_toolbar(
        &self,
        pgn_label: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let analyzing = self.active_analysis_run_id.is_some();

        let mut bar = div()
            .flex_shrink_0()
            .w_full()
            .px_6()
            .py_3()
            .bg(rgb(theme::CARD_BG))
            .border_b_1()
            .border_color(rgb(theme::CARD_DIVIDER))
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
                            .child("Analysis"),
                    )
                    .child(if let Some(filename) = pgn_label {
                        div()
                            .px_2()
                            .py(px(2.0))
                            .rounded_sm()
                            .bg(rgb(theme::ROW_ALT))
                            .text_xs()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .truncate()
                            .child(filename)
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    }),
            );

        let mut controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(toolbar_button("Open PGN", "open-pgn", false, cx, |app, cx| {
                app.open_pgn(cx)
            }))
            .child(toolbar_button("Paste PGN", "paste-pgn", false, cx, |app, cx| {
                app.paste_pgn(cx)
            }))
            .child(toolbar_button(
                "Choose engine",
                "choose-engine",
                false,
                cx,
                |app, cx| app.choose_engine(cx),
            ));

        if analyzing {
            controls = controls.child(toolbar_button(
                "Cancel analysis",
                "cancel-analysis",
                true,
                cx,
                |app, cx| app.cancel_analysis(cx),
            ));
        }
        bar = bar.child(controls);
        bar
    }

    fn sidebar_button<F>(
        &self,
        label: &'static str,
        id: &'static str,
        active: bool,
        cx: &mut Context<Self>,
        action: F,
    ) -> impl IntoElement
    where
        F: Fn(&mut Self, &mut Context<Self>) + 'static,
    {
        let bg = if active {
            theme::SIDEBAR_ACTIVE
        } else {
            theme::SIDEBAR_BG
        };
        div()
            .id(id)
            .w_full()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(rgb(bg))
            .hover(|style| style.bg(rgb(theme::SIDEBAR_HOVER)))
            .cursor_pointer()
            .text_sm()
            .font_weight(if active {
                gpui::FontWeight::SEMIBOLD
            } else {
                gpui::FontWeight::NORMAL
            })
            .text_color(rgb(theme::SIDEBAR_TEXT))
            .on_click(cx.listener(move |app, _, _, cx| action(app, cx)))
            .child(label)
    }

    pub(super) fn player_bar(
        &self,
        name: &str,
        side: Color,
        material: &game::MaterialState,
        board_size: f32,
    ) -> impl IntoElement {
        let captured_color = !side;
        let captured_counts = material.captured_by(side);
        let advantage = material.advantage_for(side);
        let has_captures = captured_counts.iter().any(|&count| count > 0);
        let icon_size = (board_size / 26.0).clamp(16.0, 22.0);
        let overlap_step = icon_size * 0.48;

        let mut captures_row = div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .min_w(px(0.0))
            .overflow_hidden();

        if has_captures {
            captures_row = captures_row
                .px(px(5.0))
                .h(px(icon_size + 4.0))
                .rounded_sm()
                .bg(rgb(theme::SAGE_PILL));
            for (index, &piece) in game::CAPTURED_PIECE_ORDER.iter().enumerate() {
                let count = captured_counts[index];
                if count == 0 {
                    continue;
                }
                let group_width = icon_size + (count - 1) as f32 * overlap_step;
                let mut group = div()
                    .relative()
                    .flex_shrink_0()
                    .w(px(group_width))
                    .h(px(icon_size));
                for offset in 0..count {
                    group = group.child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(offset as f32 * overlap_step))
                            .child(piece_token(piece, captured_color, icon_size)),
                    );
                }
                captures_row = captures_row.child(group);
            }
        }

        let mut bar = div()
            .w(px(board_size))
            .h(px(28.0))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .overflow_hidden()
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(px((board_size * 0.42).clamp(64.0, 190.0)))
                    .truncate()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .child(name.to_string()),
            )
            .child(captures_row);

        if advantage > 0 {
            bar = bar.child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child(format!("+{advantage}")),
            );
        }

        bar
    }

    pub(super) fn eval_bar(&self, eval_bar_height: f32) -> impl IntoElement {
        let board = self.current_board();
        let analysis = self.current_analysis();
        let is_waiting_for_live_analysis = board.status() == BoardStatus::Ongoing
            && analysis.is_none()
            && self.active_live_run_id.is_some();
        let is_unknown = board.status() == BoardStatus::Ongoing
            && analysis.is_none()
            && !is_waiting_for_live_analysis;
        let (white_advantage, score) = match board.status() {
            BoardStatus::Checkmate if board.side_to_move() == Color::White => (0.0, "-M".into()),
            BoardStatus::Checkmate => (1.0, "M".into()),
            BoardStatus::Stalemate => (0.5, "0.00".into()),
            BoardStatus::Ongoing => (
                analysis.map_or(self.eval_transition_from, engine::Analysis::white_advantage),
                analysis.map_or_else(
                    || {
                        if is_waiting_for_live_analysis {
                            self.eval_transition_label.clone()
                        } else {
                            "--".to_string()
                        }
                    },
                    |result| match result.terminal {
                        Some(engine::TerminalResult::WhiteWins) => "M".into(),
                        Some(engine::TerminalResult::BlackWins) => "-M".into(),
                        Some(engine::TerminalResult::Draw) => "0.00".into(),
                        None => result.score_label(),
                    },
                ),
            ),
        };
        let transition_from = self.eval_transition_from;
        let transition_id = format!("eval-bar-{}", self.eval_transition_id);
        let label_transition_id = format!("eval-label-{}", self.eval_transition_id);
        let label_start = if is_unknown {
            eval_bar_height / 2.0 - 9.0
        } else {
            eval_label_top(transition_from, eval_bar_height)
        };
        let label_end = if is_unknown {
            eval_bar_height / 2.0 - 9.0
        } else {
            eval_label_top(white_advantage, eval_bar_height)
        };
        let label_color = if white_advantage >= 0.5 {
            theme::TEXT_PRIMARY
        } else {
            theme::EVAL_WHITE
        };
        let mut score_label = div()
            .absolute()
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .text_xs()
            .font_weight(gpui::FontWeight::BOLD)
            .text_color(rgb(if is_unknown {
                theme::EVAL_WHITE
            } else {
                label_color
            }))
            .top(px(label_start));
        if is_unknown {
            score_label = score_label.px_1().rounded_sm().bg(rgb(theme::EVAL_BLACK));
        }
        let score_label = score_label.with_animation(
            label_transition_id,
            Animation::new(Duration::from_millis(420)).with_easing(ease_in_out),
            move |element, phase| element.top(px(label_start + (label_end - label_start) * phase)),
        );
        div().h(px(eval_bar_height + 28.0)).child(
            div()
                .w(px(40.0))
                .h(px(eval_bar_height))
                .relative()
                .rounded_sm()
                .overflow_hidden()
                .border_1()
                .border_color(rgb(theme::EVAL_BORDER))
                .bg(rgb(theme::EVAL_WHITE))
                .child(
                    div()
                        .id("eval-black-segment")
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(eval_bar_height * (1.0 - transition_from)))
                        .bg(rgb(theme::EVAL_BLACK))
                        .with_animation(
                            transition_id,
                            Animation::new(Duration::from_millis(420)).with_easing(ease_in_out),
                            move |element, phase| {
                                let white =
                                    transition_from + (white_advantage - transition_from) * phase;
                                element.h(px(eval_bar_height * (1.0 - white)))
                            },
                        ),
                )
                .child(score_label.child(score)),
        )
    }

    pub(super) fn moves_panel(
        &self,
        move_label: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (display_labels, suggestions, opening_summary) = self.move_review_data();
        let is_variation = self.active_variation.is_some();
        let entries = self.move_list_entries();

        let mut list = div()
            .id("move-list")
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .flex()
            .flex_col();

        for (row_idx, entry) in entries.iter().enumerate() {
            let row_bg = if row_idx % 2 == 1 {
                theme::ROW_ALT
            } else {
                theme::CARD_BG
            };
            let mut row = div()
                .id(format!("move-row-{}", row_idx))
                .w_full()
                .px_3()
                .py(px(4.0))
                .pl(px(12.0 + entry.depth as f32 * 16.0))
                .flex()
                .items_center()
                .gap_1()
                .bg(rgb(row_bg))
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(42.0))
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(entry.move_number.clone()),
                );
            let position_ref = entry.position_ref;
            let active = position_ref == self.current_position_ref();
            let mainline_index = match position_ref {
                crate::variations::PositionRef::Mainline(ply) => ply.checked_sub(1),
                crate::variations::PositionRef::Variation(_) => None,
            };
            let mut cell_inner = div().flex().items_center().gap_1().min_w(px(0.0));
            if let Some(label) =
                mainline_index.and_then(|index| display_labels.get(index).copied().flatten())
            {
                cell_inner = cell_inner.child(move_label_icon(label, 14.0));
            }
            cell_inner = cell_inner.child(div().truncate().child(entry.text.clone()));
            let mut cell = div()
                .id(format!("move-{}", entry.id))
                .flex_1()
                .min_w(px(0.0))
                .px_2()
                .py(px(3.0))
                .rounded_sm()
                .text_sm()
                .text_color(rgb(theme::TEXT_PRIMARY))
                .flex()
                .items_center()
                .justify_between()
                .gap_1()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::SURFACE_MUTED)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    match position_ref {
                        crate::variations::PositionRef::Mainline(ply) => app.navigate_to(ply, cx),
                        crate::variations::PositionRef::Variation(id) => {
                            app.navigate_to_variation(id, cx)
                        }
                    }
                    app.selected = None;
                    cx.notify();
                }))
                .child(cell_inner);
            if let Some(index) = mainline_index
                && let Some(best) = suggestions.get(index).and_then(Option::as_ref)
            {
                cell = cell.child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(theme::ENGINE_HINT))
                        .child(best.clone()),
                );
            }
            if active {
                cell = cell
                    .bg(rgb(theme::SAGE_SOFT))
                    .font_weight(gpui::FontWeight::BOLD);
            }
            row = row.child(cell);
            if let Some(delete_root) = entry.delete_root {
                row = row.child(
                    div()
                        .id(format!("delete-line-{delete_root}"))
                        .px_1()
                        .rounded_sm()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .hover(|style| style.bg(rgb(theme::SURFACE_MUTED)))
                        .cursor_pointer()
                        .on_click(
                            cx.listener(move |app, _, _, cx| app.delete_variation(delete_root, cx)),
                        )
                        .child("×"),
                );
            }
            list = list.child(row);
        }

        if entries.is_empty() && !is_variation && self.game.moves.is_empty() {
            list = list.child(
                div()
                    .px_4()
                    .py_6()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("Open or paste a PGN to review."),
            );
        }

        let subtitle = if is_variation {
            format!("Variation from move {}", (self.current_ply + 1) / 2)
        } else {
            opening_summary.unwrap_or(move_label)
        };

        let mut panel = div()
            .flex_1()
            .min_h(px(0.0))
            .max_h(relative(0.46))
            .flex()
            .flex_col()
            .rounded_lg()
            .overflow_hidden()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
            .child(
                div()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(rgb(theme::CARD_DIVIDER))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .id("back-to-summary")
                                    .flex_shrink_0()
                                    .w(px(30.0))
                                    .h(px(28.0))
                                    .rounded_md()
                                    .bg(rgb(theme::SURFACE_MUTED))
                                    .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.review_mode = false;
                                        cx.notify();
                                    }))
                                    .child("←"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child("Moves"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::ACCENT))
                                    .truncate()
                                    .child(subtitle),
                            ),
                    ),
            );

        if !is_variation && self.pgn_loaded && !self.has_game_analysis {
            panel = panel.child(div().px_3().pt_2().child(self.analysis_button(cx)));
        }
        if !self.notice.is_empty() && self.notice != "PGN loaded" {
            panel = panel.child(div().px_3().pt_2().child(self.feedback()));
        }
        if is_variation {
            panel = panel.child(div().px_3().pt_2().child(self.action_button(
                "Back to game",
                "back-to-game",
                cx,
                |app, cx| app.back_to_game(cx),
            )));
        }
        panel.child(list).child(
            div()
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(rgb(theme::CARD_DIVIDER))
                .bg(rgb(theme::ROW_ALT))
                .flex()
                .gap_2()
                .child(self.control_button("|<", "first", cx))
                .child(self.control_button("<", "previous", cx))
                .child(self.control_button(">", "next", cx))
                .child(self.control_button(">|", "last", cx)),
        )
    }

    fn feedback(&self) -> impl IntoElement {
        let (bg, ink) = if self.notice_is_error {
            (theme::ERROR_BG, theme::ERROR_TEXT)
        } else {
            (theme::NOTICE_BG, theme::NOTICE_TEXT)
        };
        let notice = if self.notice.is_empty() {
            " ".to_string()
        } else {
            self.notice.clone()
        };
        div()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(bg))
            .text_xs()
            .text_color(rgb(ink))
            .child(notice)
    }

    pub(super) fn engine_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let board = self.current_board();
        let current = self
            .shows_analysis()
            .then(|| self.current_analysis())
            .flatten();

        let (header_score, header_white_favored, header_meta) =
            if board.status() == BoardStatus::Checkmate {
                let white_won = board.side_to_move() == Color::Black;
                let winner = if white_won {
                    &self.game.white
                } else {
                    &self.game.black
                };
                (
                    if white_won { "1-0" } else { "0-1" }.to_string(),
                    white_won,
                    format!("Checkmate · {winner}"),
                )
            } else if board.status() == BoardStatus::Stalemate {
                ("½-½".to_string(), true, "Stalemate".to_string())
            } else if let Some(error) = &self.live_analysis_error {
                ("--".to_string(), true, error.clone())
            } else if self.active_live_run_id.is_some() {
                ("--".to_string(), true, "Analyzing…".to_string())
            } else if let Some(error) = &self.analysis_error {
                ("--".to_string(), true, error.clone())
            } else if let Some((completed, total)) = self.analysis_progress {
                (
                    "--".to_string(),
                    true,
                    format!("Analyzing {completed}/{total}"),
                )
            } else if let Some(result) = current {
                let meta = if result.terminal.is_some() {
                    "Game over".to_string()
                } else if result.depth >= 100 {
                    "Mate".to_string()
                } else {
                    format!("depth {}", result.depth)
                };
                (result.score_label(), result.white_advantage() >= 0.5, meta)
            } else if self.has_game_analysis {
                ("--".to_string(), true, "Not in saved review".to_string())
            } else {
                ("--".to_string(), true, "Engine off".to_string())
            };

        let header_badge_bg = if header_white_favored {
            theme::EVAL_WHITE
        } else {
            theme::EVAL_BLACK
        };
        let header_badge_fg = if header_white_favored {
            theme::TEXT_PRIMARY
        } else {
            theme::EVAL_WHITE
        };

        let mut lines = div().flex().flex_col();
        if board.status() == BoardStatus::Ongoing {
            if let Some(result) = current.filter(|r| !r.candidates.is_empty()) {
                for (row_idx, candidate) in result.candidates.iter().take(3).enumerate() {
                    let white_favored = candidate.white_mate_in.map_or_else(
                        || candidate.white_score_cp.unwrap_or(0) >= 0,
                        |mate| mate > 0,
                    );
                    let badge_bg = if white_favored {
                        theme::EVAL_WHITE
                    } else {
                        theme::EVAL_BLACK
                    };
                    let badge_fg = if white_favored {
                        theme::TEXT_PRIMARY
                    } else {
                        theme::EVAL_WHITE
                    };
                    let mut tokens = candidate.principal_variation.split_whitespace().take(6);
                    let first_move = tokens
                        .next()
                        .unwrap_or(candidate.best_move.as_str())
                        .to_string();
                    let rest_moves = tokens.collect::<Vec<_>>().join(" ");

                    let mut line_row = div()
                        .px_3()
                        .py(px(6.0))
                        .flex()
                        .items_center()
                        .gap_2()
                        .hover(|style| style.bg(rgb(theme::ROW_ALT)));
                    if row_idx > 0 {
                        line_row = line_row.border_t_1().border_color(rgb(theme::CARD_DIVIDER));
                    }
                    line_row = line_row
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(18.0))
                                .text_xs()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(format!("{}.", candidate.rank)),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(46.0))
                                .py(px(2.0))
                                .rounded_sm()
                                .border_1()
                                .border_color(rgb(theme::CARD_BORDER))
                                .bg(rgb(badge_bg))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb(badge_fg))
                                .child(candidate.score_label()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .items_center()
                                .gap_1()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(rgb(theme::TEXT_PRIMARY))
                                        .child(first_move),
                                )
                                .child(
                                    div()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .text_xs()
                                        .text_color(rgb(theme::TEXT_SECONDARY))
                                        .child(rest_moves),
                                ),
                        );
                    lines = lines.child(line_row);
                }
            }
        }

        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .rounded_lg()
            .overflow_hidden()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
            .child(
                div()
                    .px_3()
                    .py_2()
                    .bg(rgb(theme::ROW_ALT))
                    .border_b_1()
                    .border_color(rgb(theme::CARD_DIVIDER))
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
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .min_w(px(46.0))
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(rgb(theme::CARD_BORDER))
                                    .bg(rgb(header_badge_bg))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(header_badge_fg))
                                    .child(header_score),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .truncate()
                                    .child(header_meta),
                            ),
                    )
                    .child(self.search_limit_controls(cx)),
            )
            .child(self.analysis_loader())
            .child(lines)
    }

    fn analysis_loader(&self) -> impl IntoElement {
        let Some((completed, total)) = self.analysis_progress else {
            return div().into_any_element();
        };
        let progress = if total == 0 {
            0.0
        } else {
            completed as f32 / total as f32
        };
        let percentage = (progress * 100.0).round() as u32;
        let status = if self.accuracy_depth.is_some() {
            format!(
                "Calculating game accuracy · depth {}",
                self.accuracy_depth.unwrap_or(12)
            )
        } else {
            "Analyzing game".to_string()
        };
        div()
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .border_b_1()
            .border_color(rgb(theme::CARD_DIVIDER))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child(status)
                    .child(format!("{percentage}% · {completed}/{total}")),
            )
            .child(
                div()
                    .h(px(5.0))
                    .w_full()
                    .rounded_full()
                    .bg(rgb(theme::SURFACE_MUTED))
                    .child(
                        div()
                            .h_full()
                            .w(relative(progress))
                            .rounded_full()
                            .bg(rgb(theme::ACCENT)),
                    ),
            )
            .into_any_element()
    }

    fn control_button(
        &self,
        label: &'static str,
        action: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(action)
            .flex_1()
            .flex()
            .justify_center()
            .px_2()
            .py(px(6.0))
            .rounded_md()
            .bg(rgb(theme::SURFACE_MUTED))
            .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
            .text_sm()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(theme::TEXT_PRIMARY))
            .cursor_pointer()
            .on_click(cx.listener(move |app, _, _, cx| {
                let next_ply = match action {
                    "first" => 0,
                    "previous" => {
                        app.step_previous(cx);
                        return;
                    }
                    "next" => {
                        app.step_next(cx);
                        return;
                    }
                    "last" => {
                        app.step_to_line_end(cx);
                        return;
                    }
                    _ => app.current_ply,
                };
                app.navigate_to(next_ply, cx);
                app.selected = None;
                cx.notify();
            }))
            .child(label)
    }

    fn search_limit_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let value_label = match self.search_limit {
            engine::SearchLimit::MoveTime(ms) => format!("{ms}ms"),
            engine::SearchLimit::Depth(depth) => format!("d{depth}"),
        };
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .child(self.search_mode_button("T", true, cx))
            .child(self.search_mode_button("D", false, cx))
            .child(self.search_limit_step_button("-", -1, cx))
            .child(
                div()
                    .w(px(38.0))
                    .flex()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child(value_label),
            )
            .child(self.search_limit_step_button("+", 1, cx))
    }

    fn search_mode_button(
        &self,
        label: &'static str,
        time_mode: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = matches!(self.search_limit, engine::SearchLimit::MoveTime(_)) == time_mode;
        let element = div()
            .id(format!("search-mode-{label}"))
            .px(px(6.0))
            .py(px(2.0))
            .rounded_sm()
            .text_xs()
            .cursor_pointer()
            .on_click(cx.listener(move |app, _, _, cx| {
                let limit = if time_mode {
                    engine::SearchLimit::MoveTime(500)
                } else {
                    engine::SearchLimit::Depth(12)
                };
                app.set_search_limit(limit, cx);
            }))
            .child(label);
        if active {
            element
                .bg(rgb(theme::ACCENT))
                .text_color(rgb(theme::ACCENT_TEXT))
                .font_weight(gpui::FontWeight::SEMIBOLD)
        } else {
            element
                .bg(rgb(theme::SURFACE_MUTED))
                .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                .text_color(rgb(theme::TEXT_PRIMARY))
        }
    }

    fn search_limit_step_button(
        &self,
        label: &'static str,
        delta: i8,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(format!("search-limit-{label}"))
            .px(px(6.0))
            .py(px(2.0))
            .rounded_sm()
            .text_xs()
            .bg(rgb(theme::SURFACE_MUTED))
            .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
            .text_color(rgb(theme::TEXT_PRIMARY))
            .cursor_pointer()
            .on_click(cx.listener(move |app, _, _, cx| app.adjust_search_limit(delta, cx)))
            .child(label)
    }
}

fn analysis_button_state(
    game_loaded: bool,
    progress: Option<(usize, usize)>,
    analyzed: bool,
    failed: bool,
) -> Option<(String, bool)> {
    if !game_loaded {
        None
    } else if let Some((completed, total)) = progress {
        Some((format!("Analyzing {completed}/{total}"), true))
    } else if analyzed {
        None
    } else if failed {
        Some(("Retry analysis".into(), false))
    } else {
        Some(("Analyze game".into(), false))
    }
}

#[cfg(test)]
mod analysis_button_tests {
    use super::analysis_button_state;

    #[test]
    fn analysis_button_shows_the_requested_states() {
        assert_eq!(analysis_button_state(false, None, false, false), None);
        assert_eq!(
            analysis_button_state(true, None, false, false),
            Some(("Analyze game".into(), false))
        );
        assert_eq!(
            analysis_button_state(true, Some((12, 60)), false, false),
            Some(("Analyzing 12/60".into(), true))
        );
        assert_eq!(analysis_button_state(true, None, true, false), None);
        assert_eq!(
            analysis_button_state(true, None, false, true),
            Some(("Retry analysis".into(), false))
        );
    }
}

/// Compressed evaluation in `[-1.0, +1.0]` from White's POV using
/// `y = 2 / (1 + exp(-0.00368208 * cp)) - 1`. Mates map to `+1.0` / `-1.0`.
pub(super) fn compressed_eval_y(analysis: &engine::Analysis) -> f32 {
    if let Some(terminal) = analysis.terminal {
        return match terminal {
            engine::TerminalResult::WhiteWins => 1.0,
            engine::TerminalResult::BlackWins => -1.0,
            engine::TerminalResult::Draw => 0.0,
        };
    }
    if let Some(mate) = analysis.white_mate_in {
        return if mate > 0 { 1.0 } else { -1.0 };
    }
    let cp = analysis.white_score_cp.unwrap_or(0) as f64;
    let y = 2.0 / (1.0 + (-0.003_682_08 * cp).exp()) - 1.0;
    y.clamp(-1.0, 1.0) as f32
}

/// Maps `compressed_eval_y` from `[-1, +1]` to `[0, 1]` for vertical plotting.
pub(super) fn compressed_eval_unit(analysis: &engine::Analysis) -> f32 {
    ((compressed_eval_y(analysis) + 1.0) * 0.5).clamp(0.0, 1.0)
}

/// Real human-readable score for tooltips (e.g. `+8.3`, `-1.4`, `M4`, `-M2`).
pub(super) fn real_eval_label(analysis: &engine::Analysis) -> String {
    if let Some(terminal) = analysis.terminal {
        return terminal.label().into();
    }
    if let Some(mate) = analysis.white_mate_in {
        return if mate > 0 {
            format!("M{mate}")
        } else {
            format!("-M{}", mate.unsigned_abs())
        };
    }
    match analysis.white_score_cp {
        Some(cp) => {
            let pawns = cp as f64 / 100.0;
            if cp == 0 {
                "0.0".into()
            } else {
                format!("{pawns:+.1}")
            }
        }
        None => "--".into(),
    }
}

/// Numeric x-axis tick positions `(ply_index, label)` at moves `1, 5, 10, 15, ...`
/// placed at each move's actual White-ply data point.
pub(super) fn x_axis_move_ticks(total_plies: usize) -> Vec<(usize, String)> {
    if total_plies == 0 {
        return Vec::new();
    }
    let total_moves = (total_plies + 1) / 2;
    let mut ticks = Vec::new();
    let mut m = 1usize;
    while m <= total_moves {
        let ply = (m - 1) * 2 + 1;
        if ply <= total_plies {
            ticks.push((ply, m.to_string()));
        }
        m = if m == 1 { 5 } else { m + 5 };
    }
    ticks
}

#[cfg(test)]
mod eval_graph_tests {
    use super::{compressed_eval_y, real_eval_label, x_axis_move_ticks};
    use crate::engine::{Analysis, TerminalResult};

    fn cp(score: i32) -> Analysis {
        Analysis {
            depth: 12,
            candidates: Vec::new(),
            white_score_cp: Some(score),
            white_mate_in: None,
            terminal: None,
        }
    }

    #[test]
    fn compressed_eval_uses_requested_formula_and_mate_bounds() {
        assert!((compressed_eval_y(&cp(0))).abs() < 1e-6);
        let pos = compressed_eval_y(&cp(830));
        let neg = compressed_eval_y(&cp(-830));
        assert!(pos > 0.90 && pos < 1.0);
        assert!((pos + neg).abs() < 1e-5);
        assert_eq!(
            compressed_eval_y(&Analysis {
                depth: 12,
                candidates: Vec::new(),
                white_score_cp: None,
                white_mate_in: Some(4),
                terminal: None,
            }),
            1.0
        );
        assert_eq!(
            compressed_eval_y(&Analysis {
                depth: 12,
                candidates: Vec::new(),
                white_score_cp: None,
                white_mate_in: Some(-2),
                terminal: None,
            }),
            -1.0
        );
        assert_eq!(
            compressed_eval_y(&Analysis {
                depth: 0,
                candidates: Vec::new(),
                white_score_cp: None,
                white_mate_in: None,
                terminal: Some(TerminalResult::Draw),
            }),
            0.0
        );
        assert_eq!(real_eval_label(&cp(830)), "+8.3");
        assert_eq!(
            real_eval_label(&Analysis {
                depth: 12,
                candidates: Vec::new(),
                white_score_cp: None,
                white_mate_in: Some(4),
                terminal: None,
            }),
            "M4"
        );
    }

    #[test]
    fn x_axis_ticks_place_moves_1_5_10_at_actual_ply_indices() {
        let ticks = x_axis_move_ticks(30);
        assert_eq!(
            ticks,
            vec![
                (1, "1".into()),
                (9, "5".into()),
                (19, "10".into()),
                (29, "15".into()),
            ]
        );
    }
}

/// Shared horizontal position `[0.0, 1.0]` used by curve points, dots,
/// hover hit areas, and x-axis ticks so everything lines up exactly.
pub(super) fn eval_graph_x_frac(ply: usize, total_plies: usize) -> f32 {
    if total_plies == 0 {
        0.5
    } else {
        (ply as f32 / total_plies as f32).clamp(0.0, 1.0)
    }
}

/// Exact horizontal slice `[start, end]` in `[0.0, 1.0]` owned by `ply`'s
/// transparent hover hit area, centered on `eval_graph_x_frac(ply, total_plies)`.
pub(super) fn eval_graph_hit_range(ply: usize, total_plies: usize) -> (f32, f32) {
    if total_plies == 0 {
        return (0.0, 1.0);
    }
    let start = ((ply as f32 - 0.5) / total_plies as f32).max(0.0);
    let end = ((ply as f32 + 0.5) / total_plies as f32).min(1.0);
    (start, end)
}

pub(super) fn paint_evaluation_graph(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    values: &[Option<f32>],
    marks: &[(usize, Option<u32>)],
) {
    if values.is_empty() {
        return;
    }
    let left = bounds.origin.x.as_f32();
    let top = bounds.origin.y.as_f32();
    let width = bounds.size.width.as_f32().max(1.0);
    let height = bounds.size.height.as_f32().max(1.0);
    let bottom = top + height;
    let total_plies = values.len().saturating_sub(1);

    // Map y from [-1..+1] (stored as unit [0..1]) with 5% padding at top and bottom.
    let pad_y = height * 0.05;
    let inner_h = (height - pad_y * 2.0).max(1.0);
    let x_at = |ply: usize| left + width * eval_graph_x_frac(ply, total_plies);
    let y_at = |unit: f32| top + pad_y + inner_h * (1.0 - unit.clamp(0.0, 1.0));

    // One continuous white polygon from the bottom of the chart up to the evaluation curve.
    let pts: Vec<(f32, f32)> = values
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|u| (x_at(i), y_at(u))))
        .collect();
    if pts.len() >= 2 {
        let mut poly = Vec::with_capacity(pts.len() + 2);
        poly.push(point(px(pts[0].0), px(bottom)));
        for &(x, y) in &pts {
            poly.push(point(px(x), px(y)));
        }
        poly.push(point(px(pts[pts.len() - 1].0), px(bottom)));
        let mut area = PathBuilder::fill();
        area.add_polygon(&poly, true);
        if let Ok(path) = area.build() {
            window.paint_path(path, rgba(theme::GRAPH_WHITE_FILL));
        }
    }

    // Thin grey line at zero (no other gridlines and no dark outline stroke).
    let zero_y = y_at(0.5);
    let mut baseline = PathBuilder::stroke(px(1.0));
    baseline.move_to(point(px(left), px(zero_y)));
    baseline.line_to(point(px(left + width), px(zero_y)));
    if let Ok(path) = baseline.build() {
        window.paint_path(path, rgba(theme::GRAPH_ZERO_LINE));
    }

    // Coloured dots on inaccuracies, mistakes, and blunders.
    for &(ply, color) in marks {
        let Some(color) = color else { continue };
        let Some(Some(value)) = values.get(ply) else {
            continue;
        };
        let cx = x_at(ply);
        let cy = y_at(*value);
        let vertices: Vec<_> = (0..12)
            .map(|step| {
                let angle = std::f32::consts::TAU * step as f32 / 12.0;
                point(px(cx + angle.cos() * 4.2), px(cy + angle.sin() * 4.2))
            })
            .collect();
        let mut dot = PathBuilder::fill();
        dot.add_polygon(&vertices, true);
        if let Ok(path) = dot.build() {
            window.paint_path(path, rgba(color << 8 | 0xff));
        }
    }
}

fn move_label_name(label: MoveLabel) -> &'static str {
    match label {
        MoveLabel::Book => "Book",
        MoveLabel::Best => "Best",
        MoveLabel::Excellent => "Excellent",
        MoveLabel::Good => "Good",
        MoveLabel::Inaccuracy => "Inaccuracy",
        MoveLabel::Mistake => "Mistake",
        MoveLabel::Miss => "Miss",
        MoveLabel::Blunder => "Blunder",
    }
}

fn toolbar_button<F>(
    label: &'static str,
    id: &'static str,
    active: bool,
    cx: &mut Context<ReviewApp>,
    action: F,
) -> impl IntoElement
where
    F: Fn(&mut ReviewApp, &mut Context<ReviewApp>) + 'static,
{
    div()
        .id(id)
        .px_3()
        .py(px(5.0))
        .rounded_md()
        .bg(rgb(if active {
            theme::ACCENT
        } else {
            theme::SURFACE_MUTED
        }))
        .hover(|style| {
            style.bg(rgb(if active {
                theme::ACCENT_HOVER
            } else {
                theme::SURFACE_HOVER
            }))
        })
        .text_color(rgb(if active {
            theme::ACCENT_TEXT
        } else {
            theme::TEXT_PRIMARY
        }))
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .cursor_pointer()
        .on_click(cx.listener(move |app, _, _, cx| action(app, cx)))
        .child(label)
}

fn eval_label_top(white_advantage: f32, bar_height: f32) -> f32 {
    let black_height = bar_height * (1.0 - white_advantage);
    let white_height = bar_height * white_advantage;
    if white_advantage >= 0.5 {
        (black_height + white_height * 0.5 - 9.0).clamp(0.0, bar_height - 20.0)
    } else {
        (black_height * 0.5 - 9.0).clamp(0.0, bar_height - 20.0)
    }
}
