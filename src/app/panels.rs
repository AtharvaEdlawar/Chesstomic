use super::{ReviewApp, board::piece_token, move_label_icon, theme};
use crate::{engine, game, move_labels::MoveLabel};
use chess::{BoardStatus, Color, Piece};
use gpui::{
    Animation, AnimationExt, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, ease_in_out, px, relative, rgb,
};
use std::time::Duration;

impl ReviewApp {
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

    pub(super) fn sidebar(
        &self,
        sidebar_width: f32,
        pgn_label: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let live_on = self.live_analysis_enabled;
        let analyzing = self.active_analysis_run_id.is_some();

        let mut sidebar = div()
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
            .border_color(rgb(theme::SIDEBAR_BORDER));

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
                    .child(
                        div()
                            .px_2()
                            .pb_1()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::SIDEBAR_MUTED))
                            .child("GAME"),
                    )
                    .child(
                        self.sidebar_button("Open PGN", "open-pgn", false, cx, |app, cx| {
                            app.open_pgn(cx)
                        }),
                    )
                    .child(
                        self.sidebar_button("Paste PGN", "paste-pgn", false, cx, |app, cx| {
                            app.paste_pgn(cx)
                        }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pt_3()
                    .border_t_1()
                    .border_color(rgb(theme::SIDEBAR_BORDER))
                    .child(
                        div()
                            .px_2()
                            .pb_1()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::SIDEBAR_MUTED))
                            .child("ENGINE"),
                    )
                    .child(self.sidebar_button(
                        if live_on {
                            "Live analysis: On"
                        } else {
                            "Live analysis: Off"
                        },
                        "live-analysis-toggle",
                        live_on,
                        cx,
                        move |app, cx| app.toggle_live_analysis(!live_on, cx),
                    ))
                    .child(if analyzing {
                        self.sidebar_button(
                            "Cancel analysis",
                            "cancel-analysis",
                            true,
                            cx,
                            |app, cx| app.cancel_analysis(cx),
                        )
                        .into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .child(self.sidebar_button(
                        "Choose engine",
                        "choose-engine",
                        false,
                        cx,
                        |app, cx| app.choose_engine(cx),
                    )),
            );

        sidebar = sidebar.child(top);
        if let Some(filename) = pgn_label {
            sidebar = sidebar.child(
                div()
                    .px_2()
                    .pt_3()
                    .border_t_1()
                    .border_color(rgb(theme::SIDEBAR_BORDER))
                    .text_xs()
                    .text_color(rgb(theme::SIDEBAR_MUTED))
                    .truncate()
                    .child(filename),
            );
        }
        sidebar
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
        let (base_ply, line) = self.current_line();
        let is_variation = self.active_variation.is_some();

        // Group plies into chess.com-style (fullmove_number, Option<white>, Option<black>) rows.
        let mut rows: Vec<(
            usize,
            Option<(usize, crate::variations::PositionRef, chess::ChessMove)>,
            Option<(usize, crate::variations::PositionRef, chess::ChessMove)>,
        )> = Vec::new();
        for (index, &(position_ref, mv)) in line.iter().enumerate() {
            let ply_number = base_ply + index + 1;
            let move_num = (ply_number + 1) / 2;
            let is_white = ply_number % 2 == 1;
            if is_white {
                rows.push((move_num, Some((index, position_ref, mv)), None));
            } else if let Some(last) = rows.last_mut().filter(|r| r.0 == move_num && r.2.is_none())
            {
                last.2 = Some((index, position_ref, mv));
            } else {
                rows.push((move_num, None, Some((index, position_ref, mv))));
            }
        }

        let mut list = div()
            .id("move-list")
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .flex()
            .flex_col();

        for (row_idx, (move_num, white_entry, black_entry)) in rows.into_iter().enumerate() {
            let row_bg = if row_idx % 2 == 1 {
                theme::ROW_ALT
            } else {
                theme::CARD_BG
            };
            let mut row = div()
                .w_full()
                .px_3()
                .py(px(4.0))
                .flex()
                .items_center()
                .gap_1()
                .bg(rgb(row_bg))
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(30.0))
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(format!("{move_num}.")),
                );

            for entry in [white_entry, black_entry] {
                if let Some((index, position_ref, mv)) = entry {
                    let ply_number = base_ply + index + 1;
                    let text = if is_variation {
                        super::uci_move(&mv)
                    } else {
                        self.move_text(index)
                    };
                    let active = position_ref == self.current_position_ref();
                    let label_icon = if is_variation {
                        self.variations
                            .node(match position_ref {
                                crate::variations::PositionRef::Variation(id) => id,
                                _ => usize::MAX,
                            })
                            .and_then(|node| node.analysis.as_ref())
                            .and_then(|_| active.then_some(self.current_move_label()).flatten())
                    } else {
                        display_labels.get(index).copied().flatten()
                    };
                    let better_move = (!is_variation)
                        .then(|| suggestions.get(index).and_then(Option::as_ref))
                        .flatten();

                    let mut cell_inner = div().flex().items_center().gap_1().min_w(px(0.0));
                    if let Some(icon_label) = label_icon {
                        cell_inner = cell_inner.child(move_label_icon(icon_label, 14.0));
                    }
                    cell_inner = cell_inner.child(div().truncate().child(text));

                    let mut cell = div()
                        .id(format!("move-{ply_number}-{index}"))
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
                                crate::variations::PositionRef::Mainline(ply) => {
                                    app.navigate_to(ply, cx)
                                }
                                crate::variations::PositionRef::Variation(id) => {
                                    app.navigate_to_variation(id, cx)
                                }
                            }
                            app.selected = None;
                            cx.notify();
                        }))
                        .child(cell_inner);

                    if let Some(best) = better_move {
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
                } else {
                    row = row.child(div().flex_1());
                }
            }
            list = list.child(row);
        }

        if line.is_empty() && !is_variation && self.game.moves.is_empty() {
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
            format!("Variation from move {}", (base_ply + 1) / 2)
        } else {
            opening_summary.unwrap_or(move_label)
        };

        let mut panel = div()
            .flex_1()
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

        if !is_variation && self.pgn_loaded {
            panel = panel.child(div().px_3().pt_2().child(self.analysis_button(cx)));
        }
        if !self.notice.is_empty() {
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
        if !is_variation && self.current_ply < self.game.moves.len() {
            let enabled = self.side_line_mode;
            panel = panel.child(div().px_3().pt_2().child(self.action_button(
                if enabled {
                    "Cancel side line"
                } else {
                    "Explore side line"
                },
                "toggle-side-line",
                cx,
                move |app, cx| app.toggle_side_line_mode(!enabled, cx),
            )));
        }
        if self.game.has_result {
            panel = panel.child(self.accuracy_panel());
        }
        let choices = self.variations.moves_from(self.current_position_ref());
        if !choices.is_empty() {
            panel = panel.child(
                div()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(theme::CARD_DIVIDER))
                    .child(self.variation_choices(cx)),
            );
        }
        if !is_variation && self.has_game_analysis {
            panel = panel.child(
                div()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(theme::CARD_DIVIDER))
                    .child(self.move_label_counts(&display_labels)),
            );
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

    fn accuracy_panel(&self) -> impl IntoElement {
        let mut panel = div()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(rgb(theme::CARD_DIVIDER))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child("Accuracy"),
            );
        let detail = if let Some(accuracy) = self.accuracy {
            panel = panel.child(
                div()
                    .flex()
                    .justify_between()
                    .gap_2()
                    .child(accuracy_player(&self.game.white, accuracy.white))
                    .child(accuracy_player(&self.game.black, accuracy.black)),
            );
            String::new()
        } else if self.active_analysis_run_id.is_some() {
            format!(
                "Calculating at depth {}…",
                self.accuracy_depth.unwrap_or(12)
            )
        } else if let Some(error) = &self.analysis_error {
            format!("Could not calculate: {error}")
        } else {
            "Choose Analyze game to calculate both scores".into()
        };
        if !detail.is_empty() {
            panel = panel.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(detail),
            );
        }
        panel
    }

    fn variation_choices(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let choices = self.variations.moves_from(self.current_position_ref());
        if choices.is_empty() {
            return div().into_any_element();
        }
        let mut row = div().flex().flex_wrap().items_center().gap_2();
        row = row.child(
            div()
                .text_xs()
                .text_color(rgb(theme::TEXT_MUTED))
                .child("Side lines:"),
        );
        for (id, mv) in choices {
            let text = super::uci_move(&mv);
            row = row.child(
                div()
                    .id(format!("variation-choice-{id}"))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(rgb(theme::SURFACE_MUTED))
                    .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .cursor_pointer()
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.navigate_to_variation(id, cx);
                    }))
                    .child(text),
            );
        }
        row.into_any_element()
    }

    fn move_label_counts(&self, labels: &[Option<MoveLabel>]) -> impl IntoElement {
        let mut rows = div().flex().flex_col().gap_1();
        for side in [Color::White, Color::Black] {
            let player_name = if side == Color::White {
                &self.game.white
            } else {
                &self.game.black
            };
            let mut row = div().flex().items_center().gap_2();
            row = row.child(
                div()
                    .w(px(54.0))
                    .text_xs()
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .truncate()
                    .child(player_name.clone()),
            );
            for label in MoveLabel::ALL {
                let count = labels
                    .iter()
                    .enumerate()
                    .filter(|(index, move_label)| {
                        self.game.positions[*index].side_to_move() == side
                            && move_label.is_some_and(|move_label| move_label == label)
                    })
                    .count();
                row = row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(move_label_icon(label, 13.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_PRIMARY))
                                .child(count.to_string()),
                        ),
                );
            }
            rows = rows.child(row);
        }
        rows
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
                    "last" => app.game.moves.len(),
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
        Some(("Analyzed ✓".into(), true))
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
        assert_eq!(
            analysis_button_state(true, None, true, false),
            Some(("Analyzed ✓".into(), true))
        );
        assert_eq!(
            analysis_button_state(true, None, false, true),
            Some(("Retry analysis".into(), false))
        );
    }
}

fn accuracy_player(name: &str, percentage: f64) -> impl IntoElement {
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .min_w(px(0.0))
                .truncate()
                .text_xs()
                .text_color(rgb(theme::TEXT_PRIMARY))
                .child(name.to_string()),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_sm()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(theme::ACCENT))
                .child(format!("{percentage:.0}%")),
        )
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
