mod analysis;
mod arrows;
mod board;
mod panels;
mod pgn;

use crate::{
    audio::SoundEvent,
    book, engine,
    game::Game,
    move_labels::{self, MoveLabel},
    variations::{PositionRef, VariationTree},
};
use chess::{BoardStatus, ChessMove, Color, Piece, Square};
use gpui::{
    App, AppContext, Bounds, Context, InteractiveElement, IntoElement, MouseButton, MouseMoveEvent,
    ParentElement, Pixels, Point, QuitMode, Render, SharedString, StatefulInteractiveElement,
    Styled, TaskExt, TitlebarOptions, Window, WindowBounds, WindowOptions, div, img, px, rgb, size,
};
use gpui_platform::application;
use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicBool};

const MAX_BOARD_SIZE: f32 = 620.0;
const MIN_BOARD_SIZE: f32 = 220.0;

struct ReviewApp {
    game: Game,
    current_ply: usize,
    variations: VariationTree,
    active_variation: Option<usize>,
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
    live_analysis_enabled: bool,
    live_analysis_cancel: Option<Arc<AtomicBool>>,
    active_live_run_id: Option<u64>,
    live_analysis_error: Option<String>,
    eval_transition_from: f32,
    eval_transition_label: String,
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
        let material = self.current_material_state();
        let move_label = if let Some(id) = self.active_variation {
            self.variations
                .node(id)
                .map(|node| format!("Variation: {}", uci_move(&node.mv)))
                .unwrap_or_else(|| "Variation".to_string())
        } else if self.current_ply == 0 {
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
                                    .child(self.player_bar(
                                        &self.game.black,
                                        Color::Black,
                                        &material,
                                        board_size,
                                    ))
                                    .child(self.board(cx, board_size, piece_size))
                                    .child(self.player_bar(
                                        &self.game.white,
                                        Color::White,
                                        &material,
                                        board_size,
                                    )),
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
    pub(super) fn current_position_ref(&self) -> PositionRef {
        self.active_variation
            .map(PositionRef::Variation)
            .unwrap_or(PositionRef::Mainline(self.current_ply))
    }

    pub(super) fn current_board(&self) -> chess::Board {
        match self.current_position_ref() {
            PositionRef::Mainline(ply) => self.game.positions[ply],
            PositionRef::Variation(id) => self
                .variations
                .node(id)
                .map(|node| node.board)
                .unwrap_or(self.game.positions[self.current_ply]),
        }
    }

    pub(super) fn current_analysis(&self) -> Option<&engine::Analysis> {
        match self.current_position_ref() {
            PositionRef::Mainline(ply) => self.analysis.get(ply).and_then(Option::as_ref),
            PositionRef::Variation(id) => self
                .variations
                .node(id)
                .and_then(|node| node.analysis.as_ref()),
        }
    }

    pub(super) fn analysis_at(&self, position: PositionRef) -> Option<&engine::Analysis> {
        match position {
            PositionRef::Mainline(ply) => self.analysis.get(ply).and_then(Option::as_ref),
            PositionRef::Variation(id) => self
                .variations
                .node(id)
                .and_then(|node| node.analysis.as_ref()),
        }
    }

    pub(super) fn current_move_label(&self) -> Option<MoveLabel> {
        let PositionRef::Variation(id) = self.current_position_ref() else {
            return self
                .move_review_data()
                .0
                .get(self.current_ply.checked_sub(1)?)
                .copied()
                .flatten();
        };
        let node = self.variations.node(id)?;
        let before = self.analysis_at(node.parent)?;
        let after = node.analysis.as_ref()?;
        move_labels::classify_move(
            !node.board.side_to_move(),
            &uci_move(&node.mv),
            before,
            after,
            None,
        )
        .map(|assessment| assessment.label)
    }

    pub(super) fn current_last_move(&self) -> Option<ChessMove> {
        match self.current_position_ref() {
            PositionRef::Mainline(ply) => ply
                .checked_sub(1)
                .and_then(|index| self.game.moves.get(index))
                .copied(),
            PositionRef::Variation(id) => self.variations.node(id).map(|node| node.mv),
        }
    }

    pub(super) fn current_eval(&self) -> f32 {
        if let Some(analysis) = self.current_analysis() {
            return analysis.white_advantage();
        }
        match self.current_board().status() {
            BoardStatus::Checkmate if self.current_board().side_to_move() == Color::White => 0.0,
            BoardStatus::Checkmate => 1.0,
            BoardStatus::Stalemate => 0.5,
            BoardStatus::Ongoing => 0.5,
        }
    }

    pub(super) fn current_eval_label(&self) -> String {
        match self.current_board().status() {
            BoardStatus::Checkmate if self.current_board().side_to_move() == Color::White => {
                "-M".into()
            }
            BoardStatus::Checkmate => "M".into(),
            BoardStatus::Stalemate => "0.00".into(),
            BoardStatus::Ongoing => self
                .current_analysis()
                .map(engine::Analysis::score_label)
                .unwrap_or_else(|| self.eval_transition_label.clone()),
        }
    }

    pub(super) fn current_material_state(&self) -> crate::game::MaterialState {
        let start = self.game.positions[0];
        match self.current_position_ref() {
            PositionRef::Mainline(ply) => {
                crate::game::MaterialState::from_history(start, &self.game.moves[..ply])
            }
            PositionRef::Variation(id) => {
                let Some((root_ply, var_moves)) = self.variations.path_from_mainline(id) else {
                    return crate::game::MaterialState::from_history(
                        start,
                        &self.game.moves[..self.current_ply],
                    );
                };
                let mut moves = Vec::with_capacity(root_ply + var_moves.len());
                moves.extend_from_slice(&self.game.moves[..root_ply]);
                moves.extend(var_moves);
                crate::game::MaterialState::from_history(start, &moves)
            }
        }
    }

    pub(super) fn current_line(&self) -> (usize, Vec<(PositionRef, ChessMove)>) {
        match self.active_variation {
            None => (
                0,
                self.game
                    .moves
                    .iter()
                    .copied()
                    .enumerate()
                    .map(|(index, mv)| (PositionRef::Mainline(index + 1), mv))
                    .collect(),
            ),
            Some(id) => {
                let Some((base_ply, ids)) = self.variations.path_ids_from_mainline(id) else {
                    return (0, Vec::new());
                };
                let line = ids
                    .into_iter()
                    .filter_map(|id| {
                        self.variations
                            .node(id)
                            .map(|node| (PositionRef::Variation(id), node.mv))
                    })
                    .collect();
                (base_ply, line)
            }
        }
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

    pub(super) fn toggle_live_analysis(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.live_analysis_enabled == enabled {
            return;
        }
        self.live_analysis_enabled = enabled;
        self.cancel_live_analysis();
        self.live_analysis_error = None;
        if enabled {
            self.start_live_analysis(cx);
        }
        cx.notify();
    }

    pub(super) fn navigate_to(&mut self, ply: usize, cx: &mut Context<Self>) {
        let next_ply = ply.min(self.game.moves.len());
        if next_ply == self.current_ply && self.active_variation.is_none() {
            return;
        }
        let previous_eval = self.current_eval();
        let previous_eval_label = self.current_eval_label();
        self.cancel_live_analysis();
        self.active_variation = None;
        self.current_ply = next_ply;
        self.arrows.clear();
        self.arrow_start = None;
        self.arrow_hover = None;
        self.finish_position_navigation(previous_eval, previous_eval_label, cx);
    }

    pub(super) fn navigate_to_variation(&mut self, id: usize, cx: &mut Context<Self>) {
        if self.variations.node(id).is_none() {
            return;
        }
        let previous_eval = self.current_eval();
        let previous_eval_label = self.current_eval_label();
        self.cancel_live_analysis();
        self.active_variation = Some(id);
        if let Some((base_ply, _)) = self.variations.path_from_mainline(id) {
            self.current_ply = base_ply;
        }
        self.arrows.clear();
        self.arrow_start = None;
        self.arrow_hover = None;
        self.finish_position_navigation(previous_eval, previous_eval_label, cx);
    }

    pub(super) fn step_previous(&mut self, cx: &mut Context<Self>) {
        let previous_eval = self.current_eval();
        let previous_eval_label = self.current_eval_label();
        self.cancel_live_analysis();
        if let Some(id) = self.active_variation {
            if let Some(node) = self.variations.node(id) {
                match node.parent {
                    PositionRef::Mainline(ply) => {
                        self.active_variation = None;
                        self.current_ply = ply;
                    }
                    PositionRef::Variation(parent) => self.active_variation = Some(parent),
                }
            }
        } else {
            self.current_ply = self.current_ply.saturating_sub(1);
        }
        self.finish_position_navigation(previous_eval, previous_eval_label, cx);
    }

    pub(super) fn step_next(&mut self, cx: &mut Context<Self>) {
        let previous_eval = self.current_eval();
        let previous_eval_label = self.current_eval_label();
        self.cancel_live_analysis();
        let parent = self.current_position_ref();
        if let Some(child) = self.variations.child_after(parent) {
            self.active_variation = Some(child);
        } else if self.active_variation.is_none() {
            self.current_ply = (self.current_ply + 1).min(self.game.moves.len());
        }
        self.finish_position_navigation(previous_eval, previous_eval_label, cx);
    }

    pub(super) fn back_to_game(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_variation else {
            return;
        };
        let Some((base_ply, _)) = self.variations.path_from_mainline(id) else {
            return;
        };
        let previous_eval = self.current_eval();
        let previous_eval_label = self.current_eval_label();
        self.cancel_live_analysis();
        self.active_variation = None;
        self.current_ply = base_ply;
        self.finish_position_navigation(previous_eval, previous_eval_label, cx);
    }

    fn finish_position_navigation(
        &mut self,
        previous_eval: f32,
        previous_eval_label: String,
        cx: &mut Context<Self>,
    ) {
        self.selected = None;
        self.pending_promotion = None;
        self.eval_transition_from = previous_eval;
        self.eval_transition_label = previous_eval_label;
        self.eval_transition_id = self.eval_transition_id.wrapping_add(1);
        if self.live_analysis_enabled {
            self.start_live_analysis(cx);
        }
        cx.notify();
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

    pub(super) fn move_text(&self, index: usize) -> String {
        self.game.san_moves[index].clone()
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

fn move_label_icon(label: MoveLabel, size: f32) -> impl IntoElement {
    img(SharedString::from(format!(
        "move-icons/{}.svg",
        label.icon_name()
    )))
    .size(px(size))
}

pub fn run() {
    application()
        .with_assets(crate::assets::AppAssets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(1320.0), px(900.0)), cx);
            let engine_path = analysis::find_stockfish();
            let engine_status = if engine_path.is_some() {
                "STOCKFISH READY"
            } else {
                "ENGINE OFFLINE"
            };
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("ChessTomic".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |_, cx| {
                    cx.new(move |_| ReviewApp {
                        game: Game::start_position(),
                        current_ply: 0,
                        variations: VariationTree::default(),
                        active_variation: None,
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
                        live_analysis_enabled: false,
                        live_analysis_cancel: None,
                        active_live_run_id: None,
                        live_analysis_error: None,
                        eval_transition_from: 0.5,
                        eval_transition_label: "--".into(),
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

#[cfg(test)]
mod tests {
    use super::move_sound;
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
