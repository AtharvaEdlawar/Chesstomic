mod analysis;
mod arrows;
mod board;
mod dashboard;
mod openings;
mod panels;
mod pgn;
mod theme;

use crate::{
    audio::SoundEvent,
    book, engine,
    game::Game,
    move_labels::{self, MoveLabel},
    variations::{PositionRef, VariationTree},
};
use chess::{BoardStatus, ChessMove, Color, Piece, Square};
use gpui::{
    App, AppContext, Bounds, Context, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseMoveEvent, ParentElement, Pixels, Point, QuitMode, Render, SharedString,
    StatefulInteractiveElement, Styled, TaskExt, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, img, px, rgb, size,
};
use gpui_platform::application;
use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicBool};

const MAX_BOARD_SIZE: f32 = 760.0;
const MIN_BOARD_SIZE: f32 = 220.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AppPage {
    Dashboard,
    Analysis,
    Openings,
}

struct ReviewApp {
    active_page: AppPage,
    dashboard: dashboard::DashboardState,
    openings: openings::OpeningTrainerState,
    game: Game,
    focus_handle: FocusHandle,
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
    review_mode: bool,
    search_limit: engine::SearchLimit,
    engine_path: Option<PathBuf>,
    analysis: Vec<Option<engine::Analysis>>,
    analysis_progress: Option<(usize, usize)>,
    accuracy: Option<crate::accuracy::GameAccuracy>,
    accuracy_depth: Option<u8>,
    analysis_error: Option<String>,
    next_analysis_run_id: u64,
    active_analysis_run_id: Option<u64>,
    analysis_cancel: Option<Arc<AtomicBool>>,
    has_game_analysis: bool,
    live_analysis_enabled: bool,
    live_analysis_cancel: Option<Arc<AtomicBool>>,
    active_live_run_id: Option<u64>,
    live_analysis_error: Option<String>,
    eval_transition_from: f32,
    eval_transition_label: String,
    eval_transition_id: u64,
    hovered_eval_ply: Option<usize>,
    notice: String,
    notice_is_error: bool,
}

impl Render for ReviewApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let viewport_width = viewport.width.as_f32();
        let viewport_height = viewport.height.as_f32();
        let sidebar_width = (viewport_width * 0.16).clamp(176.0, 224.0);
        let right_panel_width = (viewport_width * 0.27).clamp(240.0, 350.0);
        let board_size = responsive_board_size(
            viewport_width,
            viewport_height,
            sidebar_width,
            right_panel_width,
        );
        let piece_size = board_size / 8.0 * 0.93;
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
            .map(str::to_string)
            .or_else(|| self.pgn_loaded.then(|| "Pasted PGN".to_string()));

        let mut board_area = div()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex()
            .items_center()
            .justify_center()
            .gap_3();
        if self.shows_analysis() {
            board_area = board_area.child(self.eval_bar(board_size));
        }
        board_area = board_area.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_4()
                .child(self.player_bar(&self.game.black, Color::Black, &material, board_size))
                .child(self.board(cx, board_size, piece_size))
                .child(self.player_bar(&self.game.white, Color::White, &material, board_size)),
        );

        let openings_content_w = (viewport_width - sidebar_width).max(320.0);
        let (lesson_board_size, lesson_right_width) = self
            .openings
            .lesson_layout(openings_content_w, viewport_height);
        let drag_piece_size = if self.active_page == AppPage::Openings {
            lesson_board_size / 8.0 * 0.93
        } else {
            piece_size
        };

        let main_content = match self.active_page {
            AppPage::Dashboard => self.dashboard_view(cx).into_any_element(),
            AppPage::Openings => self
                .openings_view(lesson_board_size, lesson_right_width, cx)
                .into_any_element(),
            AppPage::Analysis => div()
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex()
                .flex_col()
                .child(self.analysis_toolbar(pgn_label, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .flex()
                        .gap_6()
                        .p_6()
                        .child(board_area)
                        .child(
                            div()
                                .id("right-review-panel")
                                .flex_shrink_0()
                                .w(px(right_panel_width))
                                .h_full()
                                .min_h(px(0.0))
                                .flex()
                                .flex_col()
                                .gap_3()
                                .child(if self.review_mode {
                                    self.review_panel(move_label, cx).into_any_element()
                                } else {
                                    self.summary_panel(cx).into_any_element()
                                }),
                        ),
                )
                .into_any_element(),
        };

        div()
            .size_full()
            .relative()
            .flex()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| {
                if !app.focus_handle.is_focused(window) {
                    return;
                }
                if app.active_page == AppPage::Dashboard && app.handle_dashboard_key(event, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if app.active_page == AppPage::Openings && app.handle_openings_key(event, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if app.active_page != AppPage::Analysis {
                    return;
                }
                let direction = match event.keystroke.key.as_str() {
                    "left" => ReviewArrow::Left,
                    "right" => ReviewArrow::Right,
                    "up" => ReviewArrow::Up,
                    "down" => ReviewArrow::Down,
                    _ => return,
                };
                window.prevent_default();
                cx.stop_propagation();
                app.navigate_with_arrow(direction, cx);
            }))
            .bg(rgb(theme::CANVAS_BG))
            .text_color(rgb(theme::TEXT_PRIMARY))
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
            .child(self.sidebar(sidebar_width, cx))
            .child(main_content)
            .child(self.drag_overlay(drag_piece_size))
    }
}

impl ReviewApp {
    fn navigate_with_arrow(&mut self, direction: ReviewArrow, cx: &mut Context<Self>) {
        match direction {
            ReviewArrow::Left => self.step_previous(cx),
            ReviewArrow::Right => self.step_next(cx),
            ReviewArrow::Up => self.navigate_to(0, cx),
            ReviewArrow::Down => self.step_to_line_end(cx),
        }
    }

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

    pub(super) fn can_make_move(&self) -> bool {
        self.current_board().status() == BoardStatus::Ongoing
    }

    pub(super) fn shows_analysis(&self) -> bool {
        self.live_analysis_enabled || self.has_game_analysis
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
        match self.current_position_ref() {
            PositionRef::Variation(id) => {
                if let Some(child) = self.variations.child_after(PositionRef::Variation(id)) {
                    self.active_variation = Some(child);
                }
            }
            PositionRef::Mainline(ply) => {
                self.current_ply = (ply + 1).min(self.game.moves.len());
            }
        }
        self.finish_position_navigation(previous_eval, previous_eval_label, cx);
    }

    pub(super) fn step_to_line_end(&mut self, cx: &mut Context<Self>) {
        if let Some(mut id) = self.active_variation {
            while let Some(child) = self.variations.child_after(PositionRef::Variation(id)) {
                id = child;
            }
            self.navigate_to_variation(id, cx);
        } else {
            self.navigate_to(self.game.moves.len(), cx);
        }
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

    pub(super) fn delete_variation(&mut self, root: usize, cx: &mut Context<Self>) {
        let Some(parent) = self.variations.node(root).map(|node| node.parent) else {
            return;
        };
        let active_inside = self.active_variation.is_some_and(|active| {
            self.variations
                .path_ids_from_mainline(active)
                .is_some_and(|(_, path)| path.contains(&root))
        });
        let previous_eval = self.current_eval();
        let previous_eval_label = self.current_eval_label();
        self.variations.delete_subtree(root);
        if active_inside {
            self.cancel_live_analysis();
            match parent {
                PositionRef::Mainline(ply) => {
                    self.active_variation = None;
                    self.current_ply = ply;
                }
                PositionRef::Variation(id) => self.active_variation = Some(id),
            }
            self.finish_position_navigation(previous_eval, previous_eval_label, cx);
        } else {
            cx.notify();
        }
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
        self.arrows.clear();
        self.arrow_start = None;
        self.arrow_hover = None;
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
            .bg(rgb(theme::ACCENT))
            .hover(|style| style.bg(rgb(theme::ACCENT_HOVER)))
            .cursor_pointer()
            .text_color(rgb(theme::ACCENT_TEXT))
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

fn responsive_board_size(
    viewport_width: f32,
    viewport_height: f32,
    sidebar_width: f32,
    panel_width: f32,
) -> f32 {
    let available_width =
        (viewport_width - sidebar_width - panel_width - 120.0).max(MIN_BOARD_SIZE);
    let available_height = (viewport_height - 196.0).max(MIN_BOARD_SIZE);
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
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("ChessTomic".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    let app = cx.new(move |cx| ReviewApp {
                        active_page: AppPage::Dashboard,
                        dashboard: dashboard::DashboardState::default(),
                        openings: openings::OpeningTrainerState::default(),
                        game: Game::start_position(),
                        focus_handle: cx.focus_handle(),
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
                        review_mode: false,
                        search_limit: engine::SearchLimit::MoveTime(500),
                        engine_path,
                        analysis: vec![None; 1],
                        analysis_progress: None,
                        accuracy: None,
                        accuracy_depth: None,
                        analysis_error: None,
                        next_analysis_run_id: 1,
                        active_analysis_run_id: None,
                        analysis_cancel: None,
                        has_game_analysis: false,
                        live_analysis_enabled: true,
                        live_analysis_cancel: None,
                        active_live_run_id: None,
                        live_analysis_error: None,
                        eval_transition_from: 0.5,
                        eval_transition_label: "--".into(),
                        eval_transition_id: 0,
                        hovered_eval_ply: None,
                        notice: String::new(),
                        notice_is_error: false,
                    });
                    let focus_handle = app.read(cx).focus_handle.clone();
                    focus_handle.focus(window, cx);
                    app.update(cx, |state, cx| {
                        state.refresh_dashboard_cached_analyses();
                        state.auto_fetch_home_profile(cx);
                    });
                    app
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReviewArrow {
    Left,
    Right,
    Up,
    Down,
}

#[cfg(test)]
mod tests {
    use super::{MAX_BOARD_SIZE, move_sound, responsive_board_size};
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

    #[test]
    fn board_size_uses_available_viewport_and_scales_up_on_large_windows() {
        let full_size = responsive_board_size(1320.0, 900.0, 211.0, 350.0);
        let small_window = responsive_board_size(900.0, 600.0, 176.0, 243.0);
        let large_window = responsive_board_size(1920.0, 1080.0, 224.0, 350.0);
        assert!(full_size > 620.0);
        assert!(small_window < full_size);
        assert_eq!(large_window, MAX_BOARD_SIZE);
    }
}
