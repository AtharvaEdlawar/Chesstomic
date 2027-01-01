use super::{ReviewApp, blend_rgb, move_label_icon, move_label_square_color, move_sound, theme};
use crate::{audio, game};
use chess::{BoardStatus, ChessMove, Color, MoveGen, Piece, Square};
use gpui::{
    Animation, AnimationExt, Context, Image, ImageFormat, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, StatefulInteractiveElement, Styled,
    div, img, px, rgb, rgba,
};
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

impl ReviewApp {
    pub(super) fn board(
        &self,
        cx: &mut Context<Self>,
        board_size: f32,
        piece_size: f32,
    ) -> impl IntoElement {
        let position = self.current_board();
        let last_move = self.current_last_move();
        let selected_destination = last_move.map(|mv| mv.get_dest());
        let selected_label = self.current_move_label();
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
            .border_color(rgb(theme::BOARD_BORDER));
        for row in 0..8 {
            let mut rank_row = div().flex().flex_1();
            for col in 0..8 {
                let square_id = game::square_at(row, col);
                let light = (row + col) % 2 == 0;
                let base_color = if light {
                    theme::BOARD_LIGHT
                } else {
                    theme::BOARD_DARK
                };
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
                    theme::BOARD_HIGHLIGHT
                } else if is_last_move {
                    blend_rgb(base_color, theme::BOARD_HIGHLIGHT, 0.42)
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
                let is_dragging = self.drag_position.is_some();
                let mut square = div()
                    .id(format!("square-{square_id}"))
                    .relative()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(square_color));
                square = if is_dragging {
                    square.cursor_grabbing()
                } else {
                    square.cursor_pointer().hover(|style| style.opacity(0.92))
                };
                let square = square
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
                                element.bg(rgb(blend_rgb(
                                    theme::BOARD_DARK,
                                    theme::CHECKMATE_PULSE,
                                    pulse,
                                )))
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
        let board = if self.active_page == super::AppPage::Openings {
            let Some(board) = self.openings.active_display_board() else {
                return div().into_any_element();
            };
            board
        } else {
            self.current_board()
        };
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
        if !self.can_make_move() || self.current_board().status() != BoardStatus::Ongoing {
            return;
        }
        let board = self.current_board();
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
        let cleared_arrows =
            !self.arrows.is_empty() || self.arrow_start.is_some() || self.arrow_hover.is_some();
        self.arrows.clear();
        self.arrow_start = None;
        self.arrow_hover = None;
        if !self.can_make_move() || self.current_board().status() != BoardStatus::Ongoing {
            if cleared_arrows {
                cx.notify();
            }
            return;
        }
        let board = self.current_board();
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
        if source == destination || !self.can_make_move() {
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
        if !self.can_make_move() {
            return false;
        }
        let board = self.current_board();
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
        let parent = self.current_position_ref();
        match parent {
            crate::variations::PositionRef::Mainline(ply)
                if matches_mainline_next(&self.game, ply, chosen) =>
            {
                self.navigate_to(ply + 1, cx);
                return;
            }
            crate::variations::PositionRef::Variation(_) => {
                if let Some(child) = self.variations.child_matching(parent, chosen) {
                    self.navigate_to_variation(child, cx);
                    return;
                }
            }
            _ => {}
        }
        let board = self.current_board();
        let previous_eval = self.current_eval();
        let previous_eval_label = self.current_eval_label();
        let next_board = board.make_move_new(chosen);
        audio::play(move_sound(board, chosen, next_board));
        let variation_id = self.variations.append(parent, chosen, next_board);
        self.active_variation = Some(variation_id);
        if let Some((base_ply, _)) = self.variations.path_from_mainline(variation_id) {
            self.current_ply = base_ply;
        }
        self.eval_transition_from = previous_eval;
        self.eval_transition_label = previous_eval_label;
        self.eval_transition_id = self.eval_transition_id.wrapping_add(1);
        self.selected = None;
        self.drag_source = None;
        self.drag_start_position = None;
        self.drag_position = None;
        self.invalidate_analysis_run();
        self.analysis_error = None;
        self.live_analysis_error = None;
        if self.live_analysis_enabled {
            self.start_live_analysis(cx);
        }
        self.arrows.clear();
        self.arrow_start = None;
        self.arrow_hover = None;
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
        let side = self.current_board().side_to_move();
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
            .bg(rgb(theme::CARD_BG))
            .rounded_md()
            .overflow_hidden()
            .border_1()
            .border_color(rgb(theme::BOARD_BORDER))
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
            .bg(rgb(theme::SURFACE_MUTED))
            .text_color(rgb(theme::TEXT_PRIMARY))
            .text_sm()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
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
                    .hover(|style| style.bg(rgb(theme::SAGE_SOFT)))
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

fn matches_mainline_next(game: &game::Game, ply: usize, chosen: ChessMove) -> bool {
    game.moves.get(ply) == Some(&chosen)
}

#[cfg(test)]
mod side_line_tests {
    use super::matches_mainline_next;
    use crate::game::Game;
    use chess::{MoveGen, Square};

    #[test]
    fn replaying_the_real_next_game_move_is_recognized() {
        let game = Game::parse_pgn("1. e4 e5 2. Nf3 Nc6").unwrap();
        let real_move = game.moves[1];
        assert!(matches_mainline_next(&game, 1, real_move));
        let alternate = MoveGen::new_legal(&game.positions[1])
            .find(|mv| mv.get_source() == Square::B8 && mv.get_dest() == Square::C6)
            .unwrap();
        assert!(!matches_mainline_next(&game, 1, alternate));
    }
}

pub(super) fn piece_token(piece: Piece, side: Color, piece_size: f32) -> impl IntoElement {
    static CACHE: OnceLock<[Arc<Image>; 12]> = OnceLock::new();
    let images = CACHE.get_or_init(|| {
        let make = |bytes: &[u8]| Arc::new(Image::from_bytes(ImageFormat::Svg, bytes.to_vec()));
        [
            make(include_bytes!("../../assets/pieces/wK.svg")),
            make(include_bytes!("../../assets/pieces/wQ.svg")),
            make(include_bytes!("../../assets/pieces/wR.svg")),
            make(include_bytes!("../../assets/pieces/wB.svg")),
            make(include_bytes!("../../assets/pieces/wN.svg")),
            make(include_bytes!("../../assets/pieces/wP.svg")),
            make(include_bytes!("../../assets/pieces/bK.svg")),
            make(include_bytes!("../../assets/pieces/bQ.svg")),
            make(include_bytes!("../../assets/pieces/bR.svg")),
            make(include_bytes!("../../assets/pieces/bB.svg")),
            make(include_bytes!("../../assets/pieces/bN.svg")),
            make(include_bytes!("../../assets/pieces/bP.svg")),
        ]
    });
    let piece_idx = match piece {
        Piece::King => 0,
        Piece::Queen => 1,
        Piece::Rook => 2,
        Piece::Bishop => 3,
        Piece::Knight => 4,
        Piece::Pawn => 5,
    };
    let idx = if side == Color::White {
        piece_idx
    } else {
        piece_idx + 6
    };
    img(Arc::clone(&images[idx]))
        .w(px(piece_size))
        .h(px(piece_size))
}
