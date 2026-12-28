use super::{ReviewApp, blend_rgb, move_label_icon, move_label_square_color, move_sound, uci_move};
use crate::{audio, game};
use chess::{BoardStatus, ChessMove, Color, MoveGen, Piece, Square};
use gpui::{
    Animation, AnimationExt, Context, Image, ImageFormat, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, StatefulInteractiveElement, Styled,
    div, img, px, rgb, rgba,
};
use std::{sync::Arc, time::Duration};

impl ReviewApp {
    pub(super) fn board(
        &self,
        cx: &mut Context<Self>,
        board_size: f32,
        piece_size: f32,
    ) -> impl IntoElement {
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

    pub(super) fn drag_overlay(&self, piece_size: f32) -> impl IntoElement {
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

    pub(super) fn update_drag_position(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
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

    pub(super) fn clear_drag_if_active(&mut self, cx: &mut Context<Self>) {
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
                    .bg(rgba(0x00000044))
                    .occlude()
                    .on_click(cx.listener(|app, _, _, cx| app.cancel_promotion(cx))),
            )
            .child(column)
            .into_any_element()
    }
}

fn piece_token(piece: Piece, side: Color, piece_size: f32) -> impl IntoElement {
    let image: &[u8] = match (side, piece) {
        (Color::White, Piece::King) => include_bytes!("../../assets/pieces/wK.svg"),
        (Color::White, Piece::Queen) => include_bytes!("../../assets/pieces/wQ.svg"),
        (Color::White, Piece::Rook) => include_bytes!("../../assets/pieces/wR.svg"),
        (Color::White, Piece::Bishop) => include_bytes!("../../assets/pieces/wB.svg"),
        (Color::White, Piece::Knight) => include_bytes!("../../assets/pieces/wN.svg"),
        (Color::White, Piece::Pawn) => include_bytes!("../../assets/pieces/wP.svg"),
        (Color::Black, Piece::King) => include_bytes!("../../assets/pieces/bK.svg"),
        (Color::Black, Piece::Queen) => include_bytes!("../../assets/pieces/bQ.svg"),
        (Color::Black, Piece::Rook) => include_bytes!("../../assets/pieces/bR.svg"),
        (Color::Black, Piece::Bishop) => include_bytes!("../../assets/pieces/bB.svg"),
        (Color::Black, Piece::Knight) => include_bytes!("../../assets/pieces/bN.svg"),
        (Color::Black, Piece::Pawn) => include_bytes!("../../assets/pieces/bP.svg"),
    };
    img(Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        image.to_vec(),
    )))
    .w(px(piece_size))
    .h(px(piece_size))
}
