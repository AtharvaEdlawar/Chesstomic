use crate::{
    audio::{self, SoundEvent},
    book, engine,
    game::{self, Game},
    move_labels::{self, MoveLabel},
};
use chess::{BoardStatus, ChessMove, Color, MoveGen, Piece, Square};
use gpui::{
    Animation, AnimationExt, App, AppContext, Bounds, Context, Image, ImageFormat,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement,
    PathBuilder, Pixels, Point, QuitMode, Render, SharedString, StatefulInteractiveElement, Styled,
    TaskExt, Window, WindowBounds, WindowOptions, canvas, div, ease_in_out, img, point, px, rgb,
    rgba, size,
};
use gpui_platform::application;
use rfd::FileDialog;
use std::time::Duration;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

enum AnalysisUpdate {
    Progress {
        run_id: u64,
        position_index: usize,
        done: usize,
        total: usize,
        analysis: engine::Analysis,
    },
    Finished {
        run_id: u64,
        result: Result<Option<Vec<engine::Analysis>>, String>,
    },
}

const MAX_BOARD_SIZE: f32 = 620.0;
const MIN_BOARD_SIZE: f32 = 220.0;

struct ReviewApp {
    game: Game,
    current_ply: usize,
    selected: Option<Square>,
    pending_promotion: Option<(Square, Square)>,
    arrows: Vec<(Square, Square)>,
    arrow_start: Option<Square>,
    arrow_hover: Option<Square>,
    drag_source: Option<Square>,
    drag_start_position: Option<Point<Pixels>>,
    drag_position: Option<Point<Pixels>>,
    pgn_path: Option<PathBuf>,
    pgn_loaded: bool,
    search_limit: engine::SearchLimit,
    engine_path: Option<PathBuf>,
    engine_status: String,
    analysis: Vec<Option<engine::Analysis>>,
    analysis_progress: Option<(usize, usize)>,
    analysis_error: Option<String>,
    next_analysis_run_id: u64,
    active_analysis_run_id: Option<u64>,
    analysis_cancel: Option<Arc<AtomicBool>>,
    eval_transition_from: f32,
    eval_transition_id: u64,
    notice: String,
    notice_is_error: bool,
}

impl Render for ReviewApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let viewport_width = viewport.width.as_f32();
        let viewport_height = viewport.height.as_f32();
        let right_panel_width = (viewport_width * 0.28).clamp(240.0, 360.0);
        let board_size = responsive_board_size(viewport_width, viewport_height, right_panel_width);
        let piece_size = board_size / 8.0 * 0.93;
        let move_list_max_height = (viewport_height * 0.42).clamp(180.0, 430.0);
        let right_panel_max_height = (viewport_height - 168.0).max(260.0);
        let move_label = if self.current_ply == 0 {
            "Start position".to_string()
        } else {
            format!(
                "Move {}: {}",
                (self.current_ply + 1) / 2,
                self.move_text(self.current_ply - 1)
            )
        };
        let pgn_label = self
            .pgn_path
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or(if self.pgn_loaded {
                "Pasted PGN"
            } else {
                "No PGN loaded"
            })
            .to_string();

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(0x101411))
            .text_color(rgb(0xe7eee8))
            .on_mouse_move(cx.listener(|app, event: &MouseMoveEvent, _, cx| {
                app.update_drag_position(event.position, cx)
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|app, _, _, cx| app.clear_drag_if_active(cx)),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|app, _, _, cx| app.clear_arrow_drag_if_active(cx)),
            )
            .child(self.header(cx))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .gap_6()
                    .p_6()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .min_h(px(0.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_3()
                            .child(self.eval_bar(board_size))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_4()
                                    .child(self.player_bar(&self.game.black, board_size))
                                    .child(self.board(cx, board_size, piece_size))
                                    .child(self.player_bar(&self.game.white, board_size)),
                            ),
                    )
                    .child(
                        div()
                            .id("right-review-panel")
                            .w(px(right_panel_width))
                            .max_h(px(right_panel_max_height))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .child(self.moves_panel(move_label, move_list_max_height, cx))
                            .child(self.engine_panel(cx)),
                    ),
            )
            .child(
                div()
                    .h(px(56.0))
                    .px(px(28.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(rgb(0x29342c))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x829087))
                            .child("LOCAL GAME REVIEW"),
                    )
                    .child(div().text_sm().text_color(rgb(0x9ba69e)).child(pgn_label)),
            )
            .child(self.drag_overlay(piece_size))
    }
}

impl ReviewApp {
    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(px(64.0))
            .px(px(28.0))
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(rgb(0x29342c))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("ChessTomic"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x829087))
                            .child("GAME REVIEW"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x9fc9a9))
                            .child(self.engine_status.clone()),
                    )
                    .child(
                        self.action_button("Open PGN", "open-pgn", cx, |app, cx| app.open_pgn(cx)),
                    )
                    .child(
                        self.action_button("Paste PGN", "paste-pgn", cx, |app, cx| {
                            app.paste_pgn(cx)
                        }),
                    ),
            )
    }

    fn player_bar(&self, name: &str, board_size: f32) -> impl IntoElement {
        div()
            .w(px(board_size))
            .flex()
            .items_center()
            .px_3()
            .child(div().text_sm().child(name.to_string()))
    }

    fn eval_bar(&self, eval_bar_height: f32) -> impl IntoElement {
        let board = self.game.positions[self.current_ply];
        let analysis = self.analysis.get(self.current_ply).and_then(Option::as_ref);
        let is_unknown = board.status() == BoardStatus::Ongoing && analysis.is_none();
        let (white_advantage, score) = match board.status() {
            BoardStatus::Checkmate if board.side_to_move() == Color::White => (0.0, "-M".into()),
            BoardStatus::Checkmate => (1.0, "M".into()),
            BoardStatus::Stalemate => (0.5, "0.00".into()),
            BoardStatus::Ongoing => (
                analysis.map_or(0.5, engine::Analysis::white_advantage),
                analysis.map_or_else(
                    || "--".to_string(),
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
            0x202821
        } else {
            0xf2ead8
        };
        let mut score_label = div()
            .absolute()
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .text_xs()
            .font_weight(gpui::FontWeight::BOLD)
            .text_color(rgb(if is_unknown { 0xe7eee8 } else { label_color }))
            .top(px(label_start));
        if is_unknown {
            score_label = score_label.px_1().rounded_sm().bg(rgb(0x28332c));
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
                .border_color(rgb(0x526057))
                .bg(rgb(0xf2ead8))
                .child(
                    div()
                        .id("eval-black-segment")
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(eval_bar_height * (1.0 - transition_from)))
                        .bg(rgb(0x28332c))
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

    fn board(&self, cx: &mut Context<Self>, board_size: f32, piece_size: f32) -> impl IntoElement {
        let position = self.game.positions[self.current_ply];
        let (display_labels, _, _) = self.move_review_data();
        let selected_move_index = self.current_ply.checked_sub(1);
        let last_move = selected_move_index.and_then(|index| self.game.moves.get(index));
        let selected_destination = last_move.map(ChessMove::get_dest);
        let selected_label =
            selected_move_index.and_then(|index| display_labels.get(index).copied().flatten());
        let checkmated_king = (position.status() == BoardStatus::Checkmate)
            .then(|| position.king_square(position.side_to_move()));
        let mut board = div()
            .relative()
            .w(px(board_size))
            .h(px(board_size))
            .flex()
            .flex_col()
            .rounded_md()
            .overflow_hidden()
            .border_1()
            .border_color(rgb(0x465249));
        for row in 0..8 {
            let mut rank_row = div().flex().flex_1();
            for col in 0..8 {
                let square_id = game::square_at(row, col);
                let light = (row + col) % 2 == 0;
                let base_color = if light { 0xc4cdbb } else { 0x64806a };
                let square_selected = self.selected == Some(square_id);
                let is_last_move = last_move
                    .is_some_and(|mv| mv.get_source() == square_id || mv.get_dest() == square_id);
                let reviewed_label = if selected_destination == Some(square_id) {
                    selected_label
                } else {
                    None
                };
                let square_color = if let Some(label) = reviewed_label {
                    move_label_square_color(label)
                } else if square_selected {
                    0xc9aa58
                } else if is_last_move {
                    blend_rgb(base_color, 0xc9aa58, 0.38)
                } else {
                    base_color
                };
                let cell = match (position.piece_on(square_id), position.color_on(square_id)) {
                    _ if self.drag_source == Some(square_id) && self.drag_position.is_some() => {
                        div().into_any_element()
                    }
                    (Some(piece), Some(side)) => {
                        piece_token(piece, side, piece_size).into_any_element()
                    }
                    _ => div().into_any_element(),
                };
                let square = div()
                    .id(format!("square-{square_id}"))
                    .relative()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(square_color))
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.82))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, event: &MouseDownEvent, _, cx| {
                            app.begin_drag(square_id, event.position, cx)
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |app, _, _, cx| app.finish_drag(square_id, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |app, _, _, cx| app.begin_arrow_drag(square_id, cx)),
                    )
                    .on_mouse_move(
                        cx.listener(move |app, _, _, cx| app.update_arrow_hover(square_id, cx)),
                    )
                    .on_mouse_up(
                        MouseButton::Right,
                        cx.listener(move |app, _, _, cx| app.finish_arrow_drag(square_id, cx)),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| app.click_square(square_id, cx)))
                    .child(cell);
                let square = if selected_destination == Some(square_id) {
                    if let Some(label) = selected_label {
                        let badge_size = (board_size / 8.0 * 0.42).clamp(18.0, 32.0);
                        square.child(
                            div()
                                .absolute()
                                .top(px(2.0))
                                .right(px(2.0))
                                .w(px(badge_size))
                                .h(px(badge_size))
                                .child(move_label_icon(label, badge_size)),
                        )
                    } else {
                        square
                    }
                } else {
                    square
                };
                let square = if checkmated_king == Some(square_id) {
                    square
                        .with_animation(
                            format!("checkmate-king-{}", self.current_ply),
                            Animation::new(Duration::from_millis(900)).repeat(),
                            move |element, phase| {
                                let pulse = (phase * std::f32::consts::TAU).sin().abs();
                                element.bg(rgb(blend_rgb(0x64806a, 0xb84e4a, pulse)))
                            },
                        )
                        .into_any_element()
                } else {
                    square.into_any_element()
                };
                rank_row = rank_row.child(square);
            }
            board = board.child(rank_row);
        }
        board
            .child(self.arrow_overlay())
            .child(self.promotion_picker(cx, board_size, piece_size))
    }

    fn arrow_overlay(&self) -> impl IntoElement {
        let preview = match (self.arrow_start, self.arrow_hover) {
            (Some(from), Some(to)) if is_valid_arrow(from, to) => Some((from, to)),
            _ => None,
        };
        if self.arrows.is_empty() && preview.is_none() {
            return div().into_any_element();
        }
        let committed = self.arrows.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                for &(from, to) in &committed {
                    paint_arrow(window, bounds, from, to, rgba(0xf5a623cc));
                }
                if let Some((from, to)) = preview {
                    if !committed.contains(&(from, to)) {
                        paint_arrow(window, bounds, from, to, rgba(0xf5a62388));
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    fn drag_overlay(&self, piece_size: f32) -> impl IntoElement {
        let Some(position) = self.drag_position else {
            return div().into_any_element();
        };
        let Some(source) = self.drag_source else {
            return div().into_any_element();
        };
        let board = self.game.positions[self.current_ply];
        let (Some(piece), Some(side)) = (board.piece_on(source), board.color_on(source)) else {
            return div().into_any_element();
        };
        div()
            .absolute()
            .left(position.x - px(piece_size / 2.0))
            .top(position.y - px(piece_size / 2.0))
            .w(px(piece_size))
            .h(px(piece_size))
            .child(piece_token(piece, side, piece_size))
            .into_any_element()
    }

    fn moves_panel(
        &self,
        move_label: String,
        move_list_max_height: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (display_labels, suggestions, opening_summary) = self.move_review_data();
        let mut list = div()
            .id("move-list")
            .max_h(px(move_list_max_height))
            .overflow_y_scroll()
            .flex()
            .flex_wrap()
            .gap_2();
        for index in 0..self.game.moves.len() {
            if index % 2 == 0 {
                list = list.child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x9ba69e))
                        .child(format!("{}.", index / 2 + 1)),
                );
            }
            let label = self.move_text(index);
            let active = index + 1 == self.current_ply;
            let move_label = display_labels.get(index).copied().flatten();
            let mut move_contents = div().flex().items_center().gap_1();
            if let Some(move_label) = move_label {
                move_contents = move_contents.child(move_label_icon(move_label, 16.0));
            }
            move_contents = move_contents.child(label);
            let mut tile = div()
                .id(format!("move-{index}"))
                .px_2()
                .rounded_sm()
                .text_sm()
                .flex()
                .flex_col()
                .items_start()
                .gap_1()
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.navigate_to(index + 1);
                    app.selected = None;
                    cx.notify();
                }))
                .child(move_contents);
            if let Some(better_move) = suggestions.get(index).and_then(Option::as_ref) {
                tile = tile.child(
                    div()
                        .text_xs()
                        .text_color(rgb(0xe5b969))
                        .child(format!("Engine: {better_move}")),
                );
            }
            list = list.child(if active { tile.bg(rgb(0x2b4732)) } else { tile });
        }
        if self.game.moves.is_empty() {
            list = list.child(
                div()
                    .text_sm()
                    .text_color(rgb(0x829087))
                    .child("Open a PGN file to load its moves."),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_lg()
            .bg(rgb(0x191f1b))
            .border_1()
            .border_color(rgb(0x29342c))
            .child(
                div()
                    .text_base()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Moves"),
            )
            .child(div().text_sm().text_color(rgb(0x9ba69e)).child(move_label))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(0x9fc9a9))
                    .child(opening_summary.unwrap_or_default()),
            )
            .child(self.feedback())
            .child(self.move_label_counts(&display_labels))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(self.control_button("|<", "first", cx))
                    .child(self.control_button("<", "previous", cx))
                    .child(self.control_button(">", "next", cx))
                    .child(self.control_button(">|", "last", cx)),
            )
            .child(list)
    }

    fn move_review_data(&self) -> (Vec<Option<MoveLabel>>, Vec<Option<String>>, Option<String>) {
        let assessments =
            move_labels::assess_game(&self.game.moves, &self.game.positions, &self.analysis);
        let opening_book = book::review_game(&self.game);
        let labels = (0..self.game.moves.len())
            .map(|index| {
                if opening_book.book_moves.get(index).copied().unwrap_or(false) {
                    Some(MoveLabel::Book)
                } else {
                    assessments
                        .get(index)
                        .and_then(Option::as_ref)
                        .map(|assessment| assessment.label)
                }
            })
            .collect();
        let suggestions = assessments
            .into_iter()
            .enumerate()
            .map(|(index, assessment)| {
                if opening_book.book_moves.get(index).copied().unwrap_or(false) {
                    None
                } else {
                    assessment.and_then(|assessment| assessment.better_move)
                }
            })
            .collect();
        let opening_summary = opening_book
            .latest_opening
            .and_then(|opening| opening.display_name());
        (labels, suggestions, opening_summary)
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
                    .text_color(rgb(0x9ba69e))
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
                        .child(div().text_xs().child(count.to_string())),
                );
            }
            rows = rows.child(row);
        }
        rows
    }

    fn feedback(&self) -> impl IntoElement {
        let color = if self.notice_is_error {
            0x56312d
        } else {
            0x233129
        };
        let ink = if self.notice_is_error {
            0xffc1b7
        } else {
            0x9fc9a9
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
            .bg(rgb(color))
            .text_xs()
            .text_color(rgb(ink))
            .child(notice)
    }

    fn eval_at(&self, ply: usize) -> f32 {
        let board = self.game.positions[ply];
        match board.status() {
            BoardStatus::Checkmate if board.side_to_move() == Color::White => return 0.0,
            BoardStatus::Checkmate => return 1.0,
            BoardStatus::Stalemate => return 0.5,
            BoardStatus::Ongoing => {}
        }
        self.analysis
            .get(ply)
            .and_then(Option::as_ref)
            .map_or(0.5, engine::Analysis::white_advantage)
    }

    fn navigate_to(&mut self, ply: usize) {
        self.pending_promotion = None;
        self.arrows.clear();
        self.arrow_start = None;
        self.arrow_hover = None;
        let next_ply = ply.min(self.game.moves.len());
        if next_ply == self.current_ply {
            return;
        }
        if next_ply > self.current_ply {
            if self.game.ended_by_resignation && next_ply == self.game.moves.len() {
                audio::play(SoundEvent::Checkmate);
            } else if let (Some(mv), Some(before), Some(after)) = (
                self.game.moves.get(next_ply - 1),
                self.game.positions.get(next_ply - 1),
                self.game.positions.get(next_ply),
            ) {
                audio::play(move_sound(*before, *mv, *after));
            }
        }
        self.eval_transition_from = self.eval_at(self.current_ply);
        self.current_ply = next_ply;
        self.eval_transition_id = self.eval_transition_id.wrapping_add(1);
    }

    fn engine_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let board = self.game.positions[self.current_ply];
        let current = self.analysis.get(self.current_ply).and_then(Option::as_ref);
        let analysis_text = if board.status() == BoardStatus::Checkmate {
            let winner = match !board.side_to_move() {
                Color::White => &self.game.white,
                Color::Black => &self.game.black,
            };
            format!("Checkmate · {winner} wins")
        } else if board.status() == BoardStatus::Stalemate {
            "Stalemate · draw".into()
        } else if let Some(error) = &self.analysis_error {
            error.clone()
        } else if let Some((completed, total)) = self.analysis_progress {
            format!("Analyzing game: {completed} / {total} positions")
        } else if let Some(result) = current {
            if result.terminal.is_some() {
                result.score_label()
            } else if result.depth >= 100 {
                format!("Mate line | {}", result.score_label())
            } else {
                format!("Depth {} | {}", result.depth, result.score_label())
            }
        } else if self.analysis.iter().any(Option::is_some) {
            "This position is not in the saved analysis.".into()
        } else {
            "Analyze the whole game once. Results are cached while you review.".into()
        };
        let candidates = if board.status() != BoardStatus::Ongoing {
            "Terminal position: no legal moves to suggest.".into()
        } else {
            current
                .map(|result| {
                    result
                        .candidates
                        .iter()
                        .map(|candidate| {
                            let pv_preview = candidate
                                .principal_variation
                                .split_whitespace()
                                .take(5)
                                .collect::<Vec<_>>()
                                .join(" ");
                            format!(
                                "{}.  {}   {}\n    {}",
                                candidate.rank,
                                candidate.best_move,
                                candidate.score_label(),
                                pv_preview
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_else(|| match current {
                    Some(result) if result.terminal.is_some() => {
                        "Terminal position: no legal moves to suggest.".into()
                    }
                    Some(_) => "Stockfish did not return a candidate line.".into(),
                    None => "Up to two candidate moves will appear here.".into(),
                })
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_lg()
            .bg(rgb(0x191f1b))
            .border_1()
            .border_color(rgb(0x29342c))
            .child(
                div()
                    .text_base()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Engine analysis"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x9ba69e))
                    .child(analysis_text),
            )
            .child(div().text_xs().text_color(rgb(0xc5d0c7)).child(candidates))
            .child(self.search_limit_controls(cx))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        self.action_button("Choose engine", "choose-engine", cx, |app, cx| {
                            app.choose_engine(cx)
                        }),
                    )
                    .child(if self.active_analysis_run_id.is_some() {
                        self.action_button("Cancel", "cancel-analysis", cx, |app, cx| {
                            app.cancel_analysis(cx)
                        })
                        .into_any_element()
                    } else {
                        self.action_button("Analyze game", "analyze-game", cx, |app, cx| {
                            app.analyze_game(cx)
                        })
                        .into_any_element()
                    }),
            )
            .child(
                div().text_xs().text_color(rgb(0x829087)).child(
                    "Shows up to two Stockfish lines. Time and depth limits are per position.",
                ),
            )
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
            .py_2()
            .rounded_md()
            .bg(rgb(0x252d27))
            .hover(|style| style.bg(rgb(0x344238)))
            .cursor_pointer()
            .on_click(cx.listener(move |app, _, _, cx| {
                let next_ply = match action {
                    "first" => 0,
                    "previous" => app.current_ply.saturating_sub(1),
                    "next" => (app.current_ply + 1).min(app.game.moves.len()),
                    "last" => app.game.moves.len(),
                    _ => app.current_ply,
                };
                app.navigate_to(next_ply);
                app.selected = None;
                cx.notify();
            }))
            .child(label)
    }

    fn action_button<F>(
        &self,
        label: &'static str,
        id: &'static str,
        cx: &mut Context<Self>,
        action: F,
    ) -> impl IntoElement
    where
        F: Fn(&mut Self, &mut Context<Self>) + 'static,
    {
        div()
            .id(id)
            .px_3()
            .py_2()
            .rounded_md()
            .bg(rgb(0x9fc9a9))
            .hover(|style| style.bg(rgb(0xb1d8bb)))
            .cursor_pointer()
            .text_color(rgb(0x142017))
            .text_sm()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .on_click(cx.listener(move |app, _, _, cx| action(app, cx)))
            .child(label)
    }

    fn search_limit_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (is_time, value_label) = match self.search_limit {
            engine::SearchLimit::MoveTime(ms) => (true, format!("{ms} ms per position")),
            engine::SearchLimit::Depth(depth) => (false, format!("Depth {depth}")),
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.search_mode_button("Time", true, cx))
                    .child(self.search_mode_button("Depth", false, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_sm().text_color(rgb(0x9ba69e)).child(value_label))
                    .child(self.search_limit_step_button("-", -1, cx))
                    .child(self.search_limit_step_button("+", 1, cx))
                    .child(div().text_xs().text_color(rgb(0x829087)).child(if is_time {
                        "100-5000 ms"
                    } else {
                        "Depth 4-24"
                    })),
            )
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
            .px_2()
            .py_1()
            .rounded_md()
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
            element.bg(rgb(0x344238))
        } else {
            element.bg(rgb(0x252d27))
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
            .px_3()
            .py_1()
            .rounded_md()
            .bg(rgb(0x252d27))
            .hover(|style| style.bg(rgb(0x344238)))
            .cursor_pointer()
            .on_click(cx.listener(move |app, _, _, cx| app.adjust_search_limit(delta, cx)))
            .child(label)
    }

    fn move_text(&self, index: usize) -> String {
        self.game.san_moves[index].clone()
    }

    fn click_square(&mut self, square: Square, cx: &mut Context<Self>) {
        if self.analysis_progress.is_some()
            || self.game.positions[self.current_ply].status() != BoardStatus::Ongoing
        {
            return;
        }
        let board = self.game.positions[self.current_ply];
        if let Some(source) = self.selected {
            if source != square && self.move_piece(source, square, cx) {
                self.drag_source = None;
                return;
            }
            if board.color_on(square) == Some(board.side_to_move()) {
                self.selected = Some(square);
            } else {
                self.selected = None;
            }
        } else if board.color_on(square) == Some(board.side_to_move()) {
            self.selected = Some(square);
        }
        self.drag_source = None;
        cx.notify();
    }

    fn begin_drag(&mut self, square: Square, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.drag_source = None;
        self.drag_start_position = None;
        self.drag_position = None;
        let cleared_arrows = !self.arrows.is_empty()
            || self.arrow_start.is_some()
            || self.arrow_hover.is_some();
        self.arrows.clear();
        self.arrow_start = None;
        self.arrow_hover = None;
        if self.analysis_progress.is_some()
            || self.game.positions[self.current_ply].status() != BoardStatus::Ongoing
        {
            if cleared_arrows {
                cx.notify();
            }
            return;
        }
        let board = self.game.positions[self.current_ply];
        if board.color_on(square) == Some(board.side_to_move()) {
            self.drag_source = Some(square);
            self.drag_start_position = Some(position);
            self.selected = Some(square);
            cx.notify();
        } else if cleared_arrows {
            cx.notify();
        }
    }

    fn begin_arrow_drag(&mut self, square: Square, cx: &mut Context<Self>) {
        self.arrow_start = Some(square);
        self.arrow_hover = Some(square);
        cx.notify();
    }

    fn update_arrow_hover(&mut self, square: Square, cx: &mut Context<Self>) {
        if self.arrow_start.is_none() || self.arrow_hover == Some(square) {
            return;
        }
        self.arrow_hover = Some(square);
        cx.notify();
    }

    fn finish_arrow_drag(&mut self, destination: Square, cx: &mut Context<Self>) {
        let Some(source) = self.arrow_start.take() else {
            return;
        };
        self.arrow_hover = None;
        if is_valid_arrow(source, destination) {
            let arrow = (source, destination);
            if let Some(index) = self.arrows.iter().position(|&existing| existing == arrow) {
                self.arrows.remove(index);
            } else {
                self.arrows.push(arrow);
            }
        }
        cx.notify();
    }

    fn clear_arrow_drag_if_active(&mut self, cx: &mut Context<Self>) {
        if self.arrow_start.take().is_some() {
            self.arrow_hover = None;
            cx.notify();
        }
    }

    fn finish_drag(&mut self, destination: Square, cx: &mut Context<Self>) {
        let Some(source) = self.drag_source.take() else {
            return;
        };
        self.drag_start_position = None;
        self.drag_position = None;
        if self.analysis_progress.is_some() || source == destination {
            cx.notify();
            return;
        }
        if !self.move_piece(source, destination, cx) {
            self.selected = None;
            cx.notify();
        }
    }

    fn update_drag_position(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.drag_source.is_none() {
            return;
        }
        let Some(start) = self.drag_start_position else {
            return;
        };
        let moved = (position.x - start.x > px(4.0))
            || (start.x - position.x > px(4.0))
            || (position.y - start.y > px(4.0))
            || (start.y - position.y > px(4.0));
        if moved || self.drag_position.is_some() {
            self.drag_position = Some(position);
            cx.notify();
        }
    }

    fn clear_drag_if_active(&mut self, cx: &mut Context<Self>) {
        if self.drag_source.take().is_some() {
            self.drag_start_position = None;
            self.drag_position = None;
            cx.notify();
        }
    }

    fn move_piece(&mut self, source: Square, destination: Square, cx: &mut Context<Self>) -> bool {
        let board = self.game.positions[self.current_ply];
        let Some(chosen) = MoveGen::new_legal(&board)
            .find(|mv| mv.get_source() == source && mv.get_dest() == destination)
        else {
            return false;
        };
        if chosen.get_promotion().is_some() {
            // Wait for the player to pick a piece
            self.pending_promotion = Some((source, destination));
            self.selected = None;
            self.drag_source = None;
            self.drag_start_position = None;
            self.drag_position = None;
            cx.notify();
        } else {
            self.commit_move(chosen, cx);
        }
        true
    }

    fn choose_promotion(&mut self, piece: Piece, cx: &mut Context<Self>) {
        let Some((source, destination)) = self.pending_promotion.take() else {
            return;
        };
        self.commit_move(ChessMove::new(source, destination, Some(piece)), cx);
    }

    fn commit_move(&mut self, chosen: ChessMove, cx: &mut Context<Self>) {
        let board = self.game.positions[self.current_ply];
        let previous_eval = self.eval_at(self.current_ply);
        self.game.truncate_at(self.current_ply);
        let next_board = board.make_move_new(chosen);
        audio::play(move_sound(board, chosen, next_board));
        self.game.positions.push(next_board);
        self.game.moves.push(chosen);
        self.game.san_moves.push(uci_move(&chosen));
        self.current_ply += 1;
        self.eval_transition_from = previous_eval;
        self.eval_transition_id = self.eval_transition_id.wrapping_add(1);
        self.pgn_path = None;
        self.pgn_loaded = false;
        self.game.ended_by_resignation = false;
        self.selected = None;
        self.drag_source = None;
        self.drag_start_position = None;
        self.drag_position = None;
        self.invalidate_analysis_run();
        self.analysis_error = None;
        self.analysis.truncate(self.current_ply);
        self.analysis.push(None);
        cx.notify();
    }

    fn cancel_promotion(&mut self, cx: &mut Context<Self>) {
        if self.pending_promotion.take().is_some() {
            cx.notify();
        }
    }

    fn promotion_picker(
        &self,
        cx: &mut Context<Self>,
        board_size: f32,
        piece_size: f32,
    ) -> impl IntoElement {
        let Some((_, destination)) = self.pending_promotion else {
            return div().into_any_element();
        };
        let side = self.game.positions[self.current_ply].side_to_move();
        let col = destination.get_file().to_index();
        let at_top = destination.get_rank() == chess::Rank::Eighth;
        let square_size = (board_size - 2.0) / 8.0;
        let order = if at_top {
            [Piece::Queen, Piece::Rook, Piece::Bishop, Piece::Knight]
        } else {
            [Piece::Knight, Piece::Bishop, Piece::Rook, Piece::Queen]
        };

        let mut column = div()
            .absolute()
            .left(px(col as f32 * square_size))
            .w(px(square_size))
            .flex()
            .flex_col()
            .bg(rgb(0xf2ead8))
            .rounded_md()
            .overflow_hidden()
            .border_1()
            .border_color(rgb(0x465249))
            .shadow_lg()
            .occlude();
        column = if at_top {
            column.top_0()
        } else {
            column.bottom_0()
        };

        let cancel_btn = div()
            .id("promote-cancel")
            .h(px((square_size * 0.42).clamp(22.0, 32.0)))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0xe3e6df))
            .text_color(rgb(0x28332c))
            .text_sm()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(0xd0d5cc)))
            .on_click(cx.listener(|app, _, _, cx| app.cancel_promotion(cx)))
            .child("×");

        let mut piece_buttons = Vec::with_capacity(4);
        for piece in order {
            piece_buttons.push(
                div()
                    .id(format!("promote-{piece:?}"))
                    .w_full()
                    .h(px(square_size))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(0xc4cdbb)))
                    .on_click(cx.listener(move |app, _, _, cx| app.choose_promotion(piece, cx)))
                    .child(piece_token(piece, side, piece_size)),
            );
        }

        if at_top {
            column = column.children(piece_buttons).child(cancel_btn);
        } else {
            column = column.child(cancel_btn).children(piece_buttons);
        }

        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(
                div()
                    .id("promotion-backdrop")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .bg(gpui::rgba(0x00000044))
                    .occlude()
                    .on_click(cx.listener(|app, _, _, cx| app.cancel_promotion(cx))),
            )
            .child(column)
            .into_any_element()
    }

    fn open_pgn(&mut self, cx: &mut Context<Self>) {
        if self.analysis_progress.is_some() {
            self.notice =
                "Wait for whole-game analysis to finish before loading another PGN.".into();
            self.notice_is_error = true;
            cx.notify();
            return;
        }
        let Some(path) = FileDialog::new()
            .add_filter("PGN files", &["pgn", "txt"])
            .pick_file()
        else {
            return;
        };
        match read_pgn(&path) {
            Ok(text) => self.load_pgn_text(&text, Some(path), cx),
            Err(error) => {
                self.notice = error;
                self.notice_is_error = true;
                cx.notify();
            }
        }
    }

    fn paste_pgn(&mut self, cx: &mut Context<Self>) {
        if self.analysis_progress.is_some() {
            self.notice =
                "Wait for whole-game analysis to finish before loading another PGN.".into();
            self.notice_is_error = true;
            cx.notify();
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            self.notice = "Copy PGN text first, then choose Paste PGN.".into();
            self.notice_is_error = true;
            cx.notify();
            return;
        };
        self.load_pgn_text(&text, None, cx);
    }

    fn load_pgn_text(&mut self, text: &str, path: Option<PathBuf>, cx: &mut Context<Self>) {
        match Game::parse_pgn(text) {
            Ok(game) => {
                self.pending_promotion = None;
                self.arrows.clear();
                self.arrow_start = None;
                self.arrow_hover = None;
                let previous_eval = self.eval_at(self.current_ply);
                self.current_ply = 0;
                self.selected = None;
                self.game = game;
                self.pgn_path = path;
                self.pgn_loaded = true;
                self.invalidate_analysis_run();
                self.analysis = vec![None; self.game.positions.len()];
                self.eval_transition_from = previous_eval;
                self.eval_transition_id = self.eval_transition_id.wrapping_add(1);
                self.analysis_progress = None;
                self.analysis_error = None;
                self.notice = "PGN loaded".into();
                self.notice_is_error = false;
            }
            Err(error) => {
                self.notice = error;
                self.notice_is_error = true;
            }
        }
        cx.notify();
    }

    fn choose_engine(&mut self, cx: &mut Context<Self>) {
        if self.analysis_progress.is_some() {
            self.notice = "Wait for whole-game analysis to finish before changing engines.".into();
            self.notice_is_error = true;
            cx.notify();
            return;
        }
        let Some(path) = FileDialog::new()
            .add_filter("Stockfish executable", &["exe"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        self.engine_status = format!(
            "ENGINE: {}",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("selected")
        );
        self.engine_path = Some(path);
        self.invalidate_analysis_run();
        self.eval_transition_from = self.eval_at(self.current_ply);
        self.eval_transition_id = self.eval_transition_id.wrapping_add(1);
        self.analysis = vec![None; self.game.positions.len()];
        self.analysis_progress = None;
        self.analysis_error = None;
        self.notice = "Engine selected".into();
        self.notice_is_error = false;
        cx.notify();
    }

    fn analyze_game(&mut self, cx: &mut Context<Self>) {
        if self.active_analysis_run_id.is_some() {
            return;
        }
        let Some(executable) = self.engine_path.clone() else {
            self.analysis_error = Some("Choose Stockfish first.".into());
            cx.notify();
            return;
        };
        let positions = analysis_positions(&self.game);
        let total = positions.len();
        let run_id = self.next_analysis_run_id;
        self.next_analysis_run_id = self.next_analysis_run_id.wrapping_add(1);
        self.active_analysis_run_id = Some(run_id);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.analysis_cancel = Some(Arc::clone(&cancelled));
        self.eval_transition_from = self.eval_at(self.current_ply);
        self.eval_transition_id = self.eval_transition_id.wrapping_add(1);
        self.analysis = vec![None; total];
        self.analysis_error = None;
        self.analysis_progress = Some((0, total));
        let limit = self.search_limit;
        let (sender, receiver) = async_channel::unbounded();
        std::thread::spawn(move || {
            let result = engine::analyze_positions(
                &executable,
                &positions,
                limit,
                cancelled,
                |position_index, done, total, analysis| {
                    let _ = sender.send_blocking(AnalysisUpdate::Progress {
                        run_id,
                        position_index,
                        done,
                        total,
                        analysis: analysis.clone(),
                    });
                },
            );
            let _ = sender.send_blocking(AnalysisUpdate::Finished { run_id, result });
        });
        cx.spawn(async move |this, cx| {
            while let Ok(update) = receiver.recv().await {
                let finished = matches!(&update, AnalysisUpdate::Finished { .. });
                let _ = this.update(cx, |app, cx| {
                    let update_run_id = match &update {
                        AnalysisUpdate::Progress { run_id, .. }
                        | AnalysisUpdate::Finished { run_id, .. } => *run_id,
                    };
                    if !accepts_analysis_update(app.active_analysis_run_id, update_run_id) {
                        return;
                    }
                    match update {
                        AnalysisUpdate::Progress {
                            position_index,
                            done,
                            total,
                            analysis,
                            ..
                        } => {
                            app.analysis_progress = Some((done, total));
                            let previous_eval = app.eval_at(position_index);
                            if let Some(slot) = app.analysis.get_mut(position_index) {
                                *slot = Some(analysis);
                            }
                            if position_index == app.current_ply {
                                app.eval_transition_from = previous_eval;
                                app.eval_transition_id = app.eval_transition_id.wrapping_add(1);
                            }
                        }
                        AnalysisUpdate::Finished {
                            result: Ok(Some(results)),
                            ..
                        } => {
                            app.analysis = results.into_iter().map(Some).collect();
                            app.analysis_progress = None;
                            app.active_analysis_run_id = None;
                            app.analysis_cancel = None;
                        }
                        AnalysisUpdate::Finished {
                            result: Ok(None), ..
                        } => {
                            app.analysis_progress = None;
                            app.active_analysis_run_id = None;
                            app.analysis_cancel = None;
                        }
                        AnalysisUpdate::Finished {
                            result: Err(error), ..
                        } => {
                            app.analysis_progress = None;
                            app.active_analysis_run_id = None;
                            app.analysis_cancel = None;
                            app.analysis_error = Some(error);
                        }
                    }
                    cx.notify();
                });
                if finished {
                    break;
                }
            }
        })
        .detach();
    }

    fn cancel_analysis(&mut self, cx: &mut Context<Self>) {
        if self.active_analysis_run_id.is_none() {
            return;
        }
        if let Some(cancelled) = self.analysis_cancel.take() {
            cancelled.store(true, Ordering::SeqCst);
        }
        self.active_analysis_run_id = None;
        self.analysis_progress = None;
        self.notice = "Analysis cancelled; completed positions are kept.".into();
        self.notice_is_error = false;
        cx.notify();
    }

    fn invalidate_analysis_run(&mut self) {
        if let Some(cancelled) = self.analysis_cancel.take() {
            cancelled.store(true, Ordering::SeqCst);
        }
        self.active_analysis_run_id = None;
        self.analysis_progress = None;
    }

    fn set_search_limit(&mut self, limit: engine::SearchLimit, cx: &mut Context<Self>) {
        if self.search_limit == limit {
            return;
        }
        let previous_eval = self.eval_at(self.current_ply);
        self.invalidate_analysis_run();
        self.search_limit = limit;
        self.analysis = vec![None; self.game.positions.len()];
        self.analysis_error = None;
        self.eval_transition_from = previous_eval;
        self.eval_transition_id = self.eval_transition_id.wrapping_add(1);
        self.notice = format!("Search limit set to {}", limit.label());
        self.notice_is_error = false;
        cx.notify();
    }

    fn adjust_search_limit(&mut self, delta: i8, cx: &mut Context<Self>) {
        let limit = match self.search_limit {
            engine::SearchLimit::MoveTime(ms) => engine::SearchLimit::MoveTime(
                (ms as i32 + delta as i32 * 100).clamp(100, 5000) as u32,
            ),
            engine::SearchLimit::Depth(depth) => {
                engine::SearchLimit::Depth((depth as i16 + delta as i16).clamp(4, 24) as u8)
            }
        };
        self.set_search_limit(limit, cx);
    }
}

fn move_sound(before: chess::Board, mv: ChessMove, after: chess::Board) -> SoundEvent {
    if after.status() == BoardStatus::Checkmate {
        return SoundEvent::Checkmate;
    }
    if after.checkers().popcnt() > 0 {
        return SoundEvent::Check;
    }
    if mv.get_promotion().is_some() {
        return SoundEvent::Promotion;
    }
    let is_en_passant = before.piece_on(mv.get_source()) == Some(Piece::Pawn)
        && mv.get_source().get_file() != mv.get_dest().get_file();

    if before.piece_on(mv.get_dest()).is_some() || is_en_passant {
        return SoundEvent::Capture;
    }

    if before.piece_on(mv.get_source()) == Some(Piece::King)
        && mv
            .get_source()
            .get_file()
            .to_index()
            .abs_diff(mv.get_dest().get_file().to_index())
            > 1
    {
        return SoundEvent::Castle;
    }
    SoundEvent::Move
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

fn responsive_board_size(viewport_width: f32, viewport_height: f32, panel_width: f32) -> f32 {
    let available_width = (viewport_width - panel_width - 140.0).max(MIN_BOARD_SIZE);
    let available_height = (viewport_height - 240.0).max(MIN_BOARD_SIZE);
    available_width.min(available_height).min(MAX_BOARD_SIZE)
}

fn move_label_square_color(label: MoveLabel) -> u32 {
    match label {
        MoveLabel::Book => 0x7798bb,
        MoveLabel::Best => 0x78ad68,
        MoveLabel::Excellent => 0x86b875,
        MoveLabel::Good => 0x98bd7e,
        MoveLabel::Inaccuracy => 0xd0c15e,
        MoveLabel::Mistake => 0xe3a04f,
        MoveLabel::Miss => 0xa578bb,
        MoveLabel::Blunder => 0xd15c57,
    }
}

fn blend_rgb(from: u32, to: u32, amount: f32) -> u32 {
    let amount = amount.clamp(0.0, 1.0);
    let blend_channel = |shift: u32| {
        let start = ((from >> shift) & 0xff) as f32;
        let end = ((to >> shift) & 0xff) as f32;
        (start + (end - start) * amount).round() as u32
    };
    (blend_channel(16) << 16) | (blend_channel(8) << 8) | blend_channel(0)
}

fn accepts_analysis_update(active_run_id: Option<u64>, update_run_id: u64) -> bool {
    active_run_id == Some(update_run_id)
}

fn analysis_positions(game: &Game) -> Vec<engine::Position> {
    let starting_fen = game.positions[0].to_string();
    (0..game.positions.len())
        .map(|ply| engine::Position {
            board: game.positions[ply],
            starting_fen: starting_fen.clone(),
            moves_uci: game.moves[..ply].iter().map(uci_move).collect(),
        })
        .collect()
}

fn uci_move(mv: &ChessMove) -> String {
    let mut text = format!("{}{}", mv.get_source(), mv.get_dest());
    if let Some(promotion) = mv.get_promotion() {
        text.push(match promotion {
            Piece::Queen => 'q',
            Piece::Rook => 'r',
            Piece::Bishop => 'b',
            Piece::Knight => 'n',
            Piece::King | Piece::Pawn => unreachable!("only non-pawn pieces can promote"),
        });
    }
    text
}

fn piece_token(piece: Piece, side: Color, piece_size: f32) -> impl IntoElement {
    let image: &[u8] = match (side, piece) {
        (Color::White, Piece::King) => include_bytes!("../assets/pieces/wK.svg"),
        (Color::White, Piece::Queen) => include_bytes!("../assets/pieces/wQ.svg"),
        (Color::White, Piece::Rook) => include_bytes!("../assets/pieces/wR.svg"),
        (Color::White, Piece::Bishop) => include_bytes!("../assets/pieces/wB.svg"),
        (Color::White, Piece::Knight) => include_bytes!("../assets/pieces/wN.svg"),
        (Color::White, Piece::Pawn) => include_bytes!("../assets/pieces/wP.svg"),
        (Color::Black, Piece::King) => include_bytes!("../assets/pieces/bK.svg"),
        (Color::Black, Piece::Queen) => include_bytes!("../assets/pieces/bQ.svg"),
        (Color::Black, Piece::Rook) => include_bytes!("../assets/pieces/bR.svg"),
        (Color::Black, Piece::Bishop) => include_bytes!("../assets/pieces/bB.svg"),
        (Color::Black, Piece::Knight) => include_bytes!("../assets/pieces/bN.svg"),
        (Color::Black, Piece::Pawn) => include_bytes!("../assets/pieces/bP.svg"),
    };
    img(Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        image.to_vec(),
    )))
    .w(px(piece_size))
    .h(px(piece_size))
}

fn read_pgn(path: &std::path::Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("Could not read PGN: {error}"))?;
    if let Some(utf8) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8(utf8.to_vec())
            .map_err(|error| format!("PGN is not valid UTF-8: {error}"));
    }
    if let Some(utf16) = bytes.strip_prefix(&[0xff, 0xfe]) {
        if utf16.len() % 2 != 0 {
            return Err("PGN has an incomplete UTF-16 character.".into());
        }
        let units = utf16
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
        return char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .map_err(|error| format!("Could not decode UTF-16 PGN: {error}"));
    }
    if let Some(utf16) = bytes.strip_prefix(&[0xfe, 0xff]) {
        if utf16.len() % 2 != 0 {
            return Err("PGN has an incomplete UTF-16 character.".into());
        }
        let units = utf16
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]));
        return char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .map_err(|error| format!("Could not decode UTF-16 PGN: {error}"));
    }
    String::from_utf8(bytes).map_err(|error| format!("PGN is not valid UTF-8: {error}"))
}

fn find_stockfish() -> Option<PathBuf> {
    let provided_path = PathBuf::from(
        r"D:\stockfish-windows-x86-64-avx2\stockfish\stockfish-windows-x86-64-avx2.exe",
    );
    if provided_path.is_file() {
        return Some(provided_path);
    }

    let path_variable = std::env::var_os("PATH")?;
    std::env::split_paths(&path_variable)
        .map(|directory| directory.join("stockfish.exe"))
        .find(|path| path.is_file())
}

pub fn run() {
    application()
        .with_assets(crate::assets::AppAssets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(1320.0), px(900.0)), cx);
            let engine_path = find_stockfish();
            let engine_status = if engine_path.is_some() {
                "STOCKFISH READY"
            } else {
                "ENGINE OFFLINE"
            };
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(gpui::TitlebarOptions {
                        title: Some("ChessTomic".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |_, cx| {
                    cx.new(move |_| ReviewApp {
                        game: Game::start_position(),
                        current_ply: 0,
                        selected: None,
                        pending_promotion: None,
                        arrows: Vec::new(),
                        arrow_start: None,
                        arrow_hover: None,
                        drag_source: None,
                        drag_start_position: None,
                        drag_position: None,
                        pgn_path: None,
                        pgn_loaded: false,
                        search_limit: engine::SearchLimit::MoveTime(500),
                        engine_status: engine_status.into(),
                        engine_path,
                        analysis: vec![None; 1],
                        analysis_progress: None,
                        analysis_error: None,
                        next_analysis_run_id: 1,
                        active_analysis_run_id: None,
                        analysis_cancel: None,
                        eval_transition_from: 0.5,
                        eval_transition_id: 0,
                        notice: String::new(),
                        notice_is_error: false,
                    })
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}

fn is_valid_arrow(from: Square, to: Square) -> bool {
    if from == to {
        return false;
    }
    let df = from.get_file().to_index().abs_diff(to.get_file().to_index());
    let dr = from.get_rank().to_index().abs_diff(to.get_rank().to_index());
    df == 0 || dr == 0 || df == dr || (df == 1 && dr == 2) || (df == 2 && dr == 1)
}

fn paint_arrow(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    from: Square,
    to: Square,
    color: gpui::Rgba,
) {
    let square_size = bounds.size.width.as_f32().min(bounds.size.height.as_f32()) / 8.0;
    let origin_x = bounds.origin.x.as_f32();
    let origin_y = bounds.origin.y.as_f32();
    let center = |sq: Square| {
        let col = sq.get_file().to_index() as f32;
        let row = (7 - sq.get_rank().to_index()) as f32;
        (
            origin_x + (col + 0.5) * square_size,
            origin_y + (row + 0.5) * square_size,
        )
    };
    let (sx, sy) = center(from);
    let (ex, ey) = center(to);
    let dx = ex - sx;
    let dy = ey - sy;

    let half_shaft = square_size * 0.115;
    let half_head = square_size * 0.27;
    let head_len = square_size * 0.38;
    let start_offset = square_size * 0.24;
    let tip_pullback = square_size * 0.04;

    let df = from.get_file().to_index().abs_diff(to.get_file().to_index());
    let dr = from.get_rank().to_index().abs_diff(to.get_rank().to_index());
    let is_knight = (df == 1 && dr == 2) || (df == 2 && dr == 1);

    let pt = |x: f32, y: f32| point(px(x), px(y));
    let mut builder = PathBuilder::fill();

    if is_knight {
        let (u1x, u1y, u2x, u2y, bx, by) = if df == 2 {
            (dx.signum(), 0.0, 0.0, dy.signum(), ex, sy)
        } else {
            (0.0, dy.signum(), dx.signum(), 0.0, sx, ey)
        };
        let p0x = sx + u1x * start_offset;
        let p0y = sy + u1y * start_offset;
        let tip_x = ex - u2x * tip_pullback;
        let tip_y = ey - u2y * tip_pullback;
        let hbx = tip_x - u2x * head_len;
        let hby = tip_y - u2y * head_len;

        let vertices = [
            pt(p0x - u2x * half_shaft, p0y - u2y * half_shaft),
            pt(
                bx + u1x * half_shaft - u2x * half_shaft,
                by + u1y * half_shaft - u2y * half_shaft,
            ),
            pt(hbx + u1x * half_shaft, hby + u1y * half_shaft),
            pt(hbx + u1x * half_head, hby + u1y * half_head),
            pt(tip_x, tip_y),
            pt(hbx - u1x * half_head, hby - u1y * half_head),
            pt(hbx - u1x * half_shaft, hby - u1y * half_shaft),
            pt(
                bx - u1x * half_shaft + u2x * half_shaft,
                by - u1y * half_shaft + u2y * half_shaft,
            ),
            pt(p0x + u2x * half_shaft, p0y + u2y * half_shaft),
        ];
        builder.add_polygon(&vertices, true);
    } else {
        let len = (dx * dx + dy * dy).sqrt();
        if len < f32::EPSILON {
            return;
        }
        let ux = dx / len;
        let uy = dy / len;
        let px_n = -uy;
        let py_n = ux;

        let p0x = sx + ux * start_offset;
        let p0y = sy + uy * start_offset;
        let tip_x = ex - ux * tip_pullback;
        let tip_y = ey - uy * tip_pullback;
        let hbx = tip_x - ux * head_len;
        let hby = tip_y - uy * head_len;

        let vertices = [
            pt(p0x + px_n * half_shaft, p0y + py_n * half_shaft),
            pt(hbx + px_n * half_shaft, hby + py_n * half_shaft),
            pt(hbx + px_n * half_head, hby + py_n * half_head),
            pt(tip_x, tip_y),
            pt(hbx - px_n * half_head, hby - py_n * half_head),
            pt(hbx - px_n * half_shaft, hby - py_n * half_shaft),
            pt(p0x - px_n * half_shaft, p0y - py_n * half_shaft),
        ];
        builder.add_polygon(&vertices, true);
    }

    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn move_label_icon(label: MoveLabel, size: f32) -> impl IntoElement {
    img(SharedString::from(format!(
        "move-icons/{}.svg",
        label.icon_name()
    )))
    .size(px(size))
}

#[cfg(test)]
mod tests {
    use super::{accepts_analysis_update, is_valid_arrow, move_sound};
    use crate::audio::SoundEvent;
    use chess::{Board, ChessMove, MoveGen, Piece, Square};
    use std::str::FromStr;

    fn play(
        board: Board,
        from: Square,
        to: Square,
        promotion: Option<Piece>,
    ) -> (Board, ChessMove) {
        let mv = MoveGen::new_legal(&board)
            .find(|mv| {
                mv.get_source() == from && mv.get_dest() == to && mv.get_promotion() == promotion
            })
            .expect("test move is legal");
        (board.make_move_new(mv), mv)
    }

    #[test]
    fn valid_arrows_allow_straight_diagonal_and_knight_moves() {
        assert!(!is_valid_arrow(Square::E2, Square::E2));
        // Straight (rank and file)
        assert!(is_valid_arrow(Square::E2, Square::E4));
        assert!(is_valid_arrow(Square::A1, Square::H1));
        // Diagonal
        assert!(is_valid_arrow(Square::C1, Square::H6));
        assert!(is_valid_arrow(Square::D5, Square::B3));
        // Knight moves (both 2x1 and 1x2)
        assert!(is_valid_arrow(Square::G1, Square::F3));
        assert!(is_valid_arrow(Square::D4, Square::F5));
        assert!(is_valid_arrow(Square::D4, Square::B3));
        // Invalid shapes
        assert!(!is_valid_arrow(Square::A1, Square::B4));
        assert!(!is_valid_arrow(Square::D4, Square::F7));
    }

    #[test]
    fn outdated_analysis_run_results_are_rejected() {
        assert!(accepts_analysis_update(Some(8), 8));
        assert!(!accepts_analysis_update(Some(9), 8));
        assert!(!accepts_analysis_update(None, 8));
    }

    #[test]
    fn move_sounds_cover_normal_checkmate_castle_and_promotion() {
        let board = Board::default();
        let (after, mv) = play(board, Square::E2, Square::E4, None);
        assert_eq!(move_sound(board, mv, after), SoundEvent::Move);

        let check_board = Board::from_str("4k3/4p3/8/8/8/8/8/K3R3 w - - 0 1").unwrap();
        let (after, mv) = play(check_board, Square::E1, Square::E7, None);
        assert_eq!(move_sound(check_board, mv, after), SoundEvent::Check);

        let mut castle_board = Board::default();
        for (from, to) in [
            (Square::E2, Square::E4),
            (Square::E7, Square::E5),
            (Square::G1, Square::F3),
            (Square::B8, Square::C6),
            (Square::F1, Square::C4),
            (Square::G8, Square::F6),
        ] {
            castle_board = play(castle_board, from, to, None).0;
        }
        let (after, mv) = play(castle_board, Square::E1, Square::G1, None);
        assert_eq!(move_sound(castle_board, mv, after), SoundEvent::Castle);

        let promotion_board = Board::from_str("8/P6k/8/8/8/8/8/4K3 w - - 0 1").unwrap();
        let (after, mv) = play(promotion_board, Square::A7, Square::A8, Some(Piece::Queen));
        assert_eq!(
            move_sound(promotion_board, mv, after),
            SoundEvent::Promotion
        );

        let mate = crate::game::Game::parse_pgn("1. f3 e5 2. g4 Qh4# 0-1").unwrap();
        let index = mate.moves.len() - 1;
        assert_eq!(
            move_sound(
                mate.positions[index],
                mate.moves[index],
                mate.positions[index + 1]
            ),
            SoundEvent::Checkmate
        );
    }
}
