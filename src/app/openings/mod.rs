mod explore;
mod home;
mod lesson;
mod tree;
mod widgets;

use super::{
    ReviewApp,
    arrows::parse_uci_move,
    move_sound,
};
use crate::{
    audio, engine, game,
    opening_trainer::{
        MoveCheckResult, OpeningLine, OpeningTree, ProgressStore, TrainerMode, TrainerSession,
        uci_move,
    },
};
use chess::{Board, ChessMove, Color, MoveGen, Piece, Square};
use explore::ExploreState;
use gpui::{Context, IntoElement, KeyDownEvent, Pixels, Point};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub(super) const MOVE_ANIM_MS: u64 = 180;
const OPPONENT_DELAY_MS: u64 = 380;
const LEARN_TO_PRACTICE_DELAY_MS: u64 = 850;
const SINGLE_RUN_CELEBRATION_MS: u64 = 1100;
const MASTERED_CELEBRATION_MS: u64 = 1400;
const MISTAKE_DISPLAY_MS: u64 = 1000;
const GOOD_MOVE_MAX_CP_LOSS: i32 = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TrainerScreen {
    Home,
    Lesson,
    Tree,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HomeFilter {
    All,
    White,
    Black,
    Eco(char),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum YourOpeningsTab {
    Active,
    ToReview,
    Completed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum YourOpeningsSort {
    MostRecent,
    Progress,
    Alphabetical,
}


#[derive(Clone, Debug)]
struct SlideAnimation {
    id: u64,
    mv: ChessMove,
    piece: Piece,
    side: Color,
    is_return: bool,
}

#[derive(Clone, Debug)]
pub(super) struct CompletionOverlay {
    id: u64,
    variation_name: String,
    mastered: bool,
    clean_streak: u8,
    next_action: CompletionNext,
}

#[derive(Clone, Debug)]
enum CompletionNext {
    RepeatPractice(&'static OpeningLine),
    NextLine(&'static OpeningLine),
    AllDone,
}

#[derive(Clone, Debug)]
struct MistakeFlash {
    id: u64,
    mv: ChessMove,
    source: Square,
    dest: Square,
    piece: Piece,
    side: Color,
    board_after: Board,
    board_before: Board,
    showing_on_board: bool, // true during ~1s red X display; false after sliding back
}

#[derive(Clone, Debug)]
struct WhyExplanation {
    loading: bool,
    message: String,
    reply_arrow: Option<(Square, Square)>,
    is_good_move: bool,
}


pub(super) struct OpeningTrainerState {
    pub tree: &'static OpeningTree,
    pub progress: ProgressStore,
    pub session: TrainerSession,
    screen: TrainerScreen,
    active_family: Option<String>,
    tree_family: Option<String>,
    tree_selected_line_id: Option<String>,
    tree_return_to: TrainerScreen,
    cached_tree: Option<tree::CachedVariationTree>,
    tree_pan_x: f32,
    tree_pan_y: f32,
    tree_zoom: f32,
    tree_dragging: bool,
    tree_drag_last: Option<Point<Pixels>>,
    tree_canvas_bounds: Arc<std::sync::Mutex<(f32, f32, f32, f32)>>,
    pub search_query: String,
    pub search_focused: bool,
    home_filter: HomeFilter,
    home_show_all: bool,
    your_openings_tab: YourOpeningsTab,
    your_openings_sort: YourOpeningsSort,
    menu_open: bool,
    pub selected_square: Option<Square>,
    suppress_deselect: Option<Square>,
    waiting_for_timer: bool,
    timer_epoch: u64,
    slide_anim: Option<SlideAnimation>,
    next_anim_id: u64,
    status_override: Option<(String, bool)>,
    opening_all_done: bool,
    line_details_expanded: bool,

    // 1. Completion overlay
    completion_overlay: Option<CompletionOverlay>,

    // 2. Live evaluation bar
    show_eval_bar: bool,
    lesson_eval: Option<engine::Analysis>,
    lesson_eval_from: f32,
    lesson_eval_anim_id: u64,
    lesson_eval_run_id: u64,
    lesson_eval_cancel: Option<Arc<AtomicBool>>,

    // 3. Explore sidelines
    explore: Option<ExploreState>,

    // 4. Mistake visualization & "Why?"
    mistake_flash: Option<MistakeFlash>,
    why_explanation: Option<WhyExplanation>,
    why_run_id: u64,
    why_cancel: Option<Arc<AtomicBool>>,
}

impl Default for OpeningTrainerState {
    fn default() -> Self {
        Self {
            tree: OpeningTree::load_bundled(),
            progress: ProgressStore::load_from_disk(),
            session: TrainerSession::default(),
            screen: TrainerScreen::Home,
            active_family: None,
            tree_family: None,
            tree_selected_line_id: None,
            tree_return_to: TrainerScreen::Home,
            cached_tree: None,
            tree_pan_x: 24.0,
            tree_pan_y: 24.0,
            tree_zoom: 1.0,
            tree_dragging: false,
            tree_drag_last: None,
            tree_canvas_bounds: Arc::new(std::sync::Mutex::new((220.0, 108.0, 1000.0, 600.0))),
            search_query: String::new(),
            search_focused: false,
            home_filter: HomeFilter::All,
            home_show_all: false,
            your_openings_tab: YourOpeningsTab::Active,
            your_openings_sort: YourOpeningsSort::MostRecent,
            menu_open: false,
            selected_square: None,
            suppress_deselect: None,
            waiting_for_timer: false,
            timer_epoch: 0,
            slide_anim: None,
            next_anim_id: 1,
            status_override: None,
            opening_all_done: false,
            line_details_expanded: true,
            completion_overlay: None,
            show_eval_bar: true,
            lesson_eval: None,
            lesson_eval_from: 0.5,
            lesson_eval_anim_id: 0,
            lesson_eval_run_id: 0,
            lesson_eval_cancel: None,
            explore: None,
            mistake_flash: None,
            why_explanation: None,
            why_run_id: 0,
            why_cancel: None,
        }
    }
}

impl OpeningTrainerState {
    pub fn current_line(&self) -> Option<&'static OpeningLine> {
        let id = self.session.line_id.as_deref()?;
        self.tree.line_by_id(id)
    }

    pub fn lesson_layout(&self, content_w: f32, content_h: f32) -> (f32, f32) {
        let right_w = (content_w * 0.30).clamp(280.0, 440.0);
        let eval_bar_space = if self.show_eval_bar { 50.0 } else { 0.0 };
        let max_board_w = content_w - 40.0 - right_w - 18.0 - 32.0 - 22.0 - eval_bar_space;
        let max_board_h = content_h - 264.0;
        let board_size = max_board_w.min(max_board_h).clamp(260.0, 860.0);
        (board_size, right_w)
    }

    pub fn active_display_board(&self) -> Option<Board> {
        if let Some(explore) = &self.explore {
            return Some(explore.current_board());
        }
        if let Some(flash) = &self.mistake_flash {
            if flash.showing_on_board {
                return Some(flash.board_after);
            }
        }
        self.current_line()
            .map(|l| self.session.current_board(l))
    }

    fn bump_epoch(&mut self) -> u64 {
        self.timer_epoch = self.timer_epoch.wrapping_add(1);
        self.waiting_for_timer = false;
        self.timer_epoch
    }

    pub(super) fn cancel_engine_jobs(&mut self) {
        self.cancel_lesson_eval();
        self.cancel_why();
    }

    fn cancel_lesson_eval(&mut self) {
        if let Some(flag) = self.lesson_eval_cancel.take() {
            flag.store(true, Ordering::SeqCst);
        }
        self.lesson_eval_run_id = self.lesson_eval_run_id.wrapping_add(1);
    }

    fn cancel_why(&mut self) {
        if let Some(flag) = self.why_cancel.take() {
            flag.store(true, Ordering::SeqCst);
        }
        self.why_run_id = self.why_run_id.wrapping_add(1);
    }
}

impl ReviewApp {
    pub(super) fn handle_openings_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.openings.screen != TrainerScreen::Home || !self.openings.search_focused {
            return false;
        }
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if (mods.control || mods.platform) && key.eq_ignore_ascii_case("v") {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                let cleaned: String = text.chars().filter(|c| !c.is_control()).take(80).collect();
                self.openings.search_query.push_str(&cleaned);
                cx.notify();
            }
            return true;
        }
        if (mods.control || mods.platform) && key.eq_ignore_ascii_case("a") {
            self.openings.search_query.clear();
            cx.notify();
            return true;
        }
        match key {
            "backspace" => {
                self.openings.search_query.pop();
                cx.notify();
                true
            }
            "escape" => {
                self.openings.search_focused = false;
                cx.notify();
                true
            }
            "enter" => {
                let first = self
                    .openings
                    .tree
                    .search_families(&self.openings.search_query, 1)
                    .into_iter()
                    .next();
                if let Some((family, _, _)) = first {
                    self.open_family_lesson(&family, cx);
                }
                true
            }
            _ => {
                if let Some(ch) = event.keystroke.key_char.as_deref() {
                    if !mods.control && !mods.alt && !mods.platform {
                        let valid: String = ch.chars().filter(|c| !c.is_control()).collect();
                        if !valid.is_empty() && self.openings.search_query.len() < 80 {
                            self.openings.search_query.push_str(&valid);
                            cx.notify();
                        }
                        return true;
                    }
                } else if key.len() == 1 && !mods.control && !mods.alt && !mods.platform {
                    let ch = key.chars().next().unwrap();
                    if !ch.is_control() && self.openings.search_query.len() < 80 {
                        self.openings.search_query.push(ch);
                        cx.notify();
                    }
                    return true;
                }
                false
            }
        }
    }

    pub(super) fn toggle_home_family_color(&mut self, family: &str, cx: &mut Context<Self>) {
        let current = self.openings.progress.preferred_color(family);
        self.openings.progress.set_preferred_color(family, !current);
        self.openings.progress.save_to_disk();
        cx.notify();
    }

    pub(super) fn set_home_filter(&mut self, filter: HomeFilter, cx: &mut Context<Self>) {
        self.openings.home_filter = filter;
        self.openings.home_show_all = false;
        cx.notify();
    }

    pub(super) fn set_your_openings_tab(&mut self, tab: YourOpeningsTab, cx: &mut Context<Self>) {
        self.openings.your_openings_tab = tab;
        cx.notify();
    }

    pub(super) fn cycle_your_openings_sort(&mut self, cx: &mut Context<Self>) {
        self.openings.your_openings_sort = match self.openings.your_openings_sort {
            YourOpeningsSort::MostRecent => YourOpeningsSort::Progress,
            YourOpeningsSort::Progress => YourOpeningsSort::Alphabetical,
            YourOpeningsSort::Alphabetical => YourOpeningsSort::MostRecent,
        };
        cx.notify();
    }

    pub(super) fn open_opening_tree(
        &mut self,
        family: &str,
        return_to: TrainerScreen,
        highlight_line_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let color = self.openings.progress.preferred_color(family);
        let lines = self.openings.tree.lines_in_family(family);
        let active_line_id = highlight_line_id
            .filter(|id| lines.iter().any(|l| l.id == *id))
            .or_else(|| {
                self.openings
                    .session
                    .line_id
                    .clone()
                    .filter(|id| lines.iter().any(|l| l.id == *id))
            })
            .or_else(|| {
                self.openings
                    .tree
                    .next_line_in_family(family, None, color, &self.openings.progress)
                    .map(|l| l.id.clone())
            });
        let cached = tree::build_cached_tree(
            family,
            lines,
            color,
            &self.openings.progress,
            active_line_id.as_deref(),
        );
        self.openings.menu_open = false;
        self.openings.search_focused = false;
        self.openings.tree_family = Some(family.to_string());
        self.openings.tree_return_to = return_to;
        self.openings.tree_selected_line_id = active_line_id;
        self.openings.cached_tree = Some(cached);
        self.openings.tree_pan_x = 24.0;
        self.openings.tree_pan_y = 24.0;
        self.openings.tree_zoom = 1.0;
        self.openings.tree_dragging = false;
        self.openings.tree_drag_last = None;
        self.openings.screen = TrainerScreen::Tree;
        cx.notify();
    }

    pub(super) fn begin_tree_pan(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.openings.tree_dragging = true;
        self.openings.tree_drag_last = Some(position);
        cx.notify();
    }

    pub(super) fn update_tree_pan(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.openings.tree_dragging {
            return;
        }
        if let Some(last) = self.openings.tree_drag_last {
            let dx = (position.x - last.x).as_f32();
            let dy = (position.y - last.y).as_f32();
            if dx.abs() > 0.5 || dy.abs() > 0.5 {
                self.openings.tree_pan_x += dx;
                self.openings.tree_pan_y += dy;
                self.openings.tree_drag_last = Some(position);
                cx.notify();
            }
        }
    }

    pub(super) fn end_tree_pan(&mut self, cx: &mut Context<Self>) {
        if self.openings.tree_dragging {
            self.openings.tree_dragging = false;
            self.openings.tree_drag_last = None;
            cx.notify();
        }
    }

    pub(super) fn zoom_tree_at(
        &mut self,
        position: Point<Pixels>,
        factor: f32,
        cx: &mut Context<Self>,
    ) {
        let old_zoom = self.openings.tree_zoom;
        let new_zoom = (old_zoom * factor).clamp(0.30, 2.0);
        if (new_zoom - old_zoom).abs() < 0.001 {
            return;
        }
        let (ox, oy) = self
            .openings
            .tree_canvas_bounds
            .lock()
            .map(|b| (b.0, b.1))
            .unwrap_or((220.0, 108.0));
        let local_x = position.x.as_f32() - ox;
        let local_y = position.y.as_f32() - oy;
        let world_x = (local_x - self.openings.tree_pan_x) / old_zoom;
        let world_y = (local_y - self.openings.tree_pan_y) / old_zoom;
        self.openings.tree_zoom = new_zoom;
        self.openings.tree_pan_x = local_x - world_x * new_zoom;
        self.openings.tree_pan_y = local_y - world_y * new_zoom;
        cx.notify();
    }

    pub(super) fn close_opening_tree(&mut self, cx: &mut Context<Self>) {
        self.openings.screen = if self.openings.tree_return_to == TrainerScreen::Lesson
            && self.openings.current_line().is_some()
        {
            TrainerScreen::Lesson
        } else {
            TrainerScreen::Home
        };
        cx.notify();
    }

    pub(super) fn open_family_lesson(&mut self, family: &str, cx: &mut Context<Self>) {
        let color = self.openings.progress.preferred_color(family);
        let Some(line) = self
            .openings
            .tree
            .next_line_in_family(family, None, color, &self.openings.progress)
        else {
            return;
        };
        self.openings.progress.touch_family(family, color);
        self.openings.progress.save_to_disk();
        self.openings.active_family = Some(family.to_string());
        self.openings.screen = TrainerScreen::Lesson;
        self.openings.search_focused = false;
        self.openings.search_query.clear();
        self.openings.menu_open = false;
        self.openings.opening_all_done = false;
        self.openings.session.player_color = color;
        self.start_guided_line(line, TrainerMode::Learn, cx);
    }

    pub(super) fn return_to_openings_home(&mut self, cx: &mut Context<Self>) {
        self.openings.bump_epoch();
        self.openings.cancel_lesson_eval();
        self.openings.cancel_why();
        self.openings.screen = TrainerScreen::Home;
        self.openings.menu_open = false;
        self.openings.slide_anim = None;
        self.openings.completion_overlay = None;
        self.openings.explore = None;
        self.openings.mistake_flash = None;
        self.openings.why_explanation = None;
        self.openings.selected_square = None;
        self.openings.status_override = None;
        self.openings.lesson_eval = None;
        self.drag_source = None;
        self.drag_start_position = None;
        self.drag_position = None;
        cx.notify();
    }

    fn start_guided_line(
        &mut self,
        line: &'static OpeningLine,
        mode: TrainerMode,
        cx: &mut Context<Self>,
    ) {
        self.openings.bump_epoch();
        self.openings.cancel_why();
        self.openings.selected_square = None;
        self.openings.slide_anim = None;
        self.openings.completion_overlay = None;
        self.openings.explore = None;
        self.openings.mistake_flash = None;
        self.openings.why_explanation = None;
        self.openings.status_override = None;
        self.openings.opening_all_done = false;
        self.drag_source = None;
        self.drag_start_position = None;
        self.drag_position = None;
        self.openings.session.mode = mode;
        self.openings.session.start_line(line);

        self.start_lesson_eval(cx);
        if !self.openings.session.is_player_turn(line) && !self.openings.session.is_finished(line) {
            self.schedule_opponent_reply(cx);
        }
        cx.notify();
    }

    pub(super) fn switch_lesson_side(&mut self, cx: &mut Context<Self>) {
        let new_color = !self.openings.session.player_color;
        self.openings.session.player_color = new_color;
        self.openings.menu_open = false;
        if let Some(family) = self.openings.active_family.clone() {
            self.openings.progress.set_preferred_color(&family, new_color);
            self.openings.progress.save_to_disk();
        }
        if let Some(line) = self.openings.current_line() {
            self.start_guided_line(line, TrainerMode::Learn, cx);
        }
    }

    pub(super) fn toggle_lesson_eval_bar(&mut self, cx: &mut Context<Self>) {
        self.openings.show_eval_bar = !self.openings.show_eval_bar;
        self.openings.menu_open = false;
        if self.openings.show_eval_bar {
            self.start_lesson_eval(cx);
        } else {
            self.openings.cancel_lesson_eval();
            self.openings.lesson_eval = None;
        }
        cx.notify();
    }

    pub(super) fn restart_opening_line(&mut self, cx: &mut Context<Self>) {
        self.openings.menu_open = false;
        let mode = self.openings.session.mode;
        if let Some(line) = self.openings.current_line() {
            self.start_guided_line(line, mode, cx);
        }
    }

    pub(super) fn next_opening_line(&mut self, cx: &mut Context<Self>) {
        self.openings.menu_open = false;
        let Some(family) = self.openings.active_family.clone() else {
            return;
        };
        let current_id = self.openings.session.line_id.as_deref();
        let color = self.openings.session.player_color;
        if let Some(next_line) =
            self.openings
                .tree
                .next_line_in_family(&family, current_id, color, &self.openings.progress)
        {
            self.openings.progress.touch_family(&family, color);
            self.openings.progress.save_to_disk();
            self.start_guided_line(next_line, TrainerMode::Learn, cx);
        }
    }

    pub(super) fn reveal_opening_hint(&mut self, cx: &mut Context<Self>) {
        if self.openings.waiting_for_timer
            || self.openings.explore.is_some()
            || self.openings.session.mode != TrainerMode::Practice
        {
            return;
        }
        if let Some(line) = self.openings.current_line() {
            if self.openings.session.reveal_hint(line).is_some() {
                self.openings.status_override = Some(("Follow the arrow".into(), false));
                cx.notify();
            }
        }
    }

    pub(super) fn toggle_line_details(&mut self, cx: &mut Context<Self>) {
        self.openings.line_details_expanded = !self.openings.line_details_expanded;
        cx.notify();
    }

    pub(super) fn bottom_line_primary_action(&mut self, cx: &mut Context<Self>) {
        if self.openings.explore.is_some() {
            self.exit_explore_mode(cx);
            return;
        }
        if self.openings.waiting_for_timer || self.openings.completion_overlay.is_some() {
            return;
        }
        let Some(line) = self.openings.current_line() else {
            return;
        };
        if !self.openings.session.is_player_turn(line) {
            return;
        }
        if self.openings.session.mode == TrainerMode::Learn {
            let ply = self.openings.session.current_ply;
            if let Some(&mv) = line.moves.get(ply) {
                self.attempt_opening_move(mv.get_source(), mv.get_dest(), true, cx);
            }
        } else {
            self.reveal_opening_hint(cx);
        }
    }


    // -----------------------------------------------------------------------
    // 2. Background Live Evaluation Bar (cancels stale searches immediately)
    // -----------------------------------------------------------------------
    pub(super) fn start_lesson_eval(&mut self, cx: &mut Context<Self>) {
        self.openings.cancel_lesson_eval();
        if !self.openings.show_eval_bar || self.openings.screen != TrainerScreen::Lesson {
            return;
        }
        let Some(executable) = self.engine_path.clone() else {
            self.openings.lesson_eval = None;
            return;
        };
        let (board, moves_uci) = if let Some(explore) = &self.openings.explore {
            (explore.current_board(), explore.all_uci_moves())
        } else if let Some(line) = self.openings.current_line() {
            let ply = self.openings.session.current_ply;
            (
                self.openings.session.current_board(line),
                line.moves[..ply].iter().map(uci_move).collect(),
            )
        } else {
            return;
        };

        // Keep previous advantage for smooth transition animation, but clear stale text.
        if let Some(prev) = &self.openings.lesson_eval {
            self.openings.lesson_eval_from = prev.white_advantage();
        }
        self.openings.lesson_eval = None;

        if let Some(terminal) = engine::terminal_analysis(board) {
            self.openings.lesson_eval = Some(terminal);
            self.openings.lesson_eval_anim_id = self.openings.lesson_eval_anim_id.wrapping_add(1);
            return;
        }

        let position = engine::Position {
            board,
            starting_fen: Board::default().to_string(),
            moves_uci,
        };
        let run_id = self.openings.lesson_eval_run_id;
        let cancelled = Arc::new(AtomicBool::new(false));
        self.openings.lesson_eval_cancel = Some(Arc::clone(&cancelled));

        let (sender, receiver) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let result = engine::analyze_positions(
                &executable,
                &[position],
                engine::SearchLimit::MoveTime(350),
                cancelled,
                |_, _, _, _| {},
            );
            let _ = sender.send_blocking(result);
        });

        cx.spawn(async move |this, cx| {
            let Ok(result) = receiver.recv().await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if app.openings.lesson_eval_run_id != run_id {
                    return; // Stale search result discarded.
                }
                app.openings.lesson_eval_cancel = None;
                if let Ok(Some(mut results)) = result {
                    if let Some(analysis) = results.pop() {
                        app.openings.lesson_eval = Some(analysis);
                        app.openings.lesson_eval_anim_id =
                            app.openings.lesson_eval_anim_id.wrapping_add(1);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }


    // -----------------------------------------------------------------------
    // 4. Mistake display (~1s red X, then smooth slide back) & "Why?" button
    // -----------------------------------------------------------------------
    fn show_mistake_on_board(
        &mut self,
        source: Square,
        dest: Square,
        board_before: Board,
        cx: &mut Context<Self>,
    ) {
        let Some(legal_mv) = MoveGen::new_legal(&board_before)
            .find(|mv| mv.get_source() == source && mv.get_dest() == dest)
        else {
            return;
        };
        let Some(piece) = board_before.piece_on(source) else {
            return;
        };
        let Some(side) = board_before.color_on(source) else {
            return;
        };
        let board_after = board_before.make_move_new(legal_mv);
        let flash_id = self.openings.next_anim_id;
        self.openings.next_anim_id = self.openings.next_anim_id.wrapping_add(1);
        self.openings.mistake_flash = Some(MistakeFlash {
            id: flash_id,
            mv: legal_mv,
            source,
            dest,
            piece,
            side,
            board_after,
            board_before,
            showing_on_board: true,
        });
        self.openings.why_explanation = None;
        self.openings.waiting_for_timer = true;
        let epoch = self.openings.timer_epoch;

        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(MISTAKE_DISPLAY_MS))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.openings.timer_epoch != epoch {
                    return;
                }
                app.openings.waiting_for_timer = false;
                if let Some(flash) = &mut app.openings.mistake_flash {
                    if flash.id == flash_id && flash.showing_on_board {
                        flash.showing_on_board = false;
                        let reverse = ChessMove::new(flash.dest, flash.source, None);
                        let piece = flash.piece;
                        let side = flash.side;
                        app.trigger_slide_animation_raw(reverse, piece, side, true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn ask_why_mistake(&mut self, cx: &mut Context<Self>) {
        let Some(flash) = self.openings.mistake_flash.clone() else {
            return;
        };
        let Some(line) = self.openings.current_line() else {
            return;
        };
        let Some(executable) = self.engine_path.clone() else {
            self.openings.why_explanation = Some(WhyExplanation {
                loading: false,
                message: "Stockfish not found.".into(),
                reply_arrow: None,
                is_good_move: false,
            });
            cx.notify();
            return;
        };

        self.openings.cancel_why();
        let run_id = self.openings.why_run_id;
        let cancelled = Arc::new(AtomicBool::new(false));
        self.openings.why_cancel = Some(Arc::clone(&cancelled));
        self.openings.why_explanation = Some(WhyExplanation {
            loading: true,
            message: "Checking Stockfish…".into(),
            reply_arrow: None,
            is_good_move: false,
        });

        let ply = self.openings.session.current_ply;
        let mut moves_before: Vec<String> = line.moves[..ply].iter().map(uci_move).collect();
        let mut moves_after = moves_before.clone();
        moves_after.push(uci_move(&flash.mv));
        let start_fen = Board::default().to_string();
        let pos_before = engine::Position {
            board: flash.board_before,
            starting_fen: start_fen.clone(),
            moves_uci: std::mem::take(&mut moves_before),
        };
        let pos_after = engine::Position {
            board: flash.board_after,
            starting_fen: start_fen,
            moves_uci: moves_after,
        };
        let player_color = self.openings.session.player_color;
        let board_after = flash.board_after;

        let (sender, receiver) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let result = engine::analyze_positions(
                &executable,
                &[pos_before, pos_after],
                engine::SearchLimit::Depth(12),
                cancelled,
                |_, _, _, _| {},
            );
            let _ = sender.send_blocking(result);
        });

        cx.spawn(async move |this, cx| {
            let Ok(result) = receiver.recv().await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if app.openings.why_run_id != run_id {
                    return;
                }
                app.openings.why_cancel = None;
                let explanation = match result {
                    Ok(Some(results)) if results.len() == 2 => {
                        let before = &results[0];
                        let after = &results[1];
                        let before_cp = eval_cp_for_side(before, player_color);
                        let after_cp = eval_cp_for_side(after, player_color);
                        let delta_cp = after_cp - before_cp;
                        let delta_str = format!("{:+.1}", delta_cp as f32 / 100.0);
                        let b_str = crate::app::panels::real_eval_label(before);
                        let a_str = crate::app::panels::real_eval_label(after);

                        let best_reply_uci =
                            after.candidates.first().map(|c| c.best_move.as_str());
                        let reply_arrow = best_reply_uci.and_then(parse_uci_move);
                        let reply_san = reply_arrow
                            .and_then(|(s, d)| {
                                MoveGen::new_legal(&board_after)
                                    .find(|m| m.get_source() == s && m.get_dest() == d)
                            })
                            .map(|m| game::san_for_move(&board_after, m));

                        if delta_cp >= -GOOD_MOVE_MAX_CP_LOSS {
                            WhyExplanation {
                                loading: false,
                                message: format!("Good move, but not this line ({b_str} → {a_str})"),
                                reply_arrow: None,
                                is_good_move: true,
                            }
                        } else if let Some(san) = reply_san {
                            WhyExplanation {
                                loading: false,
                                message: format!(
                                    "After {san}: {b_str} → {a_str} ({delta_str})"
                                ),
                                reply_arrow,
                                is_good_move: false,
                            }
                        } else {
                            WhyExplanation {
                                loading: false,
                                message: format!("Eval: {b_str} → {a_str} ({delta_str})"),
                                reply_arrow,
                                is_good_move: false,
                            }
                        }
                    }
                    Ok(_) => WhyExplanation {
                        loading: false,
                        message: "Analysis cancelled.".into(),
                        reply_arrow: None,
                        is_good_move: false,
                    },
                    Err(err) => WhyExplanation {
                        loading: false,
                        message: err,
                        reply_arrow: None,
                        is_good_move: false,
                    },
                };
                app.openings.why_explanation = Some(explanation);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Animations, Opponent Auto-Reply, and Completion Overlay
    // -----------------------------------------------------------------------
    pub(super) fn trigger_slide_animation(
        &mut self,
        mv: ChessMove,
        before: Board,
        is_return: bool,
        cx: &mut Context<Self>,
    ) {
        let (Some(piece), Some(side)) =
            (before.piece_on(mv.get_source()), before.color_on(mv.get_source()))
        else {
            return;
        };
        self.trigger_slide_animation_raw(mv, piece, side, is_return, cx);
    }

    fn trigger_slide_animation_raw(
        &mut self,
        mv: ChessMove,
        piece: Piece,
        side: Color,
        is_return: bool,
        cx: &mut Context<Self>,
    ) {
        let anim_id = self.openings.next_anim_id;
        self.openings.next_anim_id = self.openings.next_anim_id.wrapping_add(1);
        self.openings.slide_anim = Some(SlideAnimation {
            id: anim_id,
            mv,
            piece,
            side,
            is_return,
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(MOVE_ANIM_MS + 20))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app
                    .openings
                    .slide_anim
                    .as_ref()
                    .is_some_and(|a| a.id == anim_id)
                {
                    app.openings.slide_anim = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn schedule_opponent_reply(&mut self, cx: &mut Context<Self>) {
        let epoch = self.openings.bump_epoch();
        self.openings.waiting_for_timer = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(OPPONENT_DELAY_MS))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.openings.timer_epoch != epoch
                    || app.openings.screen != TrainerScreen::Lesson
                    || app.openings.explore.is_some()
                {
                    return;
                }
                app.openings.waiting_for_timer = false;
                let Some(line) = app.openings.current_line() else {
                    return;
                };
                let ply_before = app.openings.session.current_ply;
                if let Some(opp_mv) = app.openings.session.advance_opponent_move(line) {
                    if let (Some(&before), Some(&after)) = (
                        line.positions.get(ply_before),
                        line.positions.get(ply_before + 1),
                    ) {
                        audio::play(move_sound(before, opp_mv, after));
                        app.trigger_slide_animation(opp_mv, before, false, cx);
                    }
                    app.start_lesson_eval(cx);
                    if app.openings.session.is_finished(line) {
                        app.handle_line_finished(line, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn skip_completion_overlay(&mut self, cx: &mut Context<Self>) {
        let Some(overlay) = self.openings.completion_overlay.take() else {
            return;
        };
        self.openings.bump_epoch();
        match overlay.next_action {
            CompletionNext::RepeatPractice(line) => {
                self.start_guided_line(line, TrainerMode::Practice, cx);
            }
            CompletionNext::NextLine(next_line) => {
                self.start_guided_line(next_line, TrainerMode::Learn, cx);
            }
            CompletionNext::AllDone => {
                self.openings.opening_all_done = true;
                self.openings.status_override = Some(("Opening complete!".into(), false));
                cx.notify();
            }
        }
    }

    fn handle_line_finished(&mut self, line: &'static OpeningLine, cx: &mut Context<Self>) {
        let epoch = self.openings.bump_epoch();
        self.openings.waiting_for_timer = true;
        let mode = self.openings.session.mode;
        let family = self.openings.active_family.clone();
        let color = self.openings.session.player_color;

        if mode == TrainerMode::Learn {
            self.openings.status_override = Some(("Now repeat from memory".into(), false));
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(LEARN_TO_PRACTICE_DELAY_MS))
                    .await;
                let _ = this.update(cx, |app, cx| {
                    if app.openings.timer_epoch != epoch
                        || app.openings.screen != TrainerScreen::Lesson
                    {
                        return;
                    }
                    app.start_guided_line(line, TrainerMode::Practice, cx);
                });
            })
            .detach();
        } else {
            let progress = self
                .openings
                .session
                .maybe_record_completion(line, &mut self.openings.progress);
            if let Some(ref fam) = family {
                self.openings.progress.touch_family(fam, color);
            }
            self.openings.progress.save_to_disk();

            let completed_now = progress.as_ref().is_some_and(|p| p.completed);
            let streak = progress.as_ref().map_or(0, |p| p.clean_streak);
            let next_action = if completed_now {
                if let Some(ref fam) = family {
                    let all_lines = self.openings.tree.lines_in_family(fam);
                    let all_done = all_lines
                        .iter()
                        .all(|l| self.openings.progress.is_completed(&l.id, color));
                    if all_done {
                        CompletionNext::AllDone
                    } else if let Some(next_line) = self.openings.tree.next_line_in_family(
                        fam,
                        Some(&line.id),
                        color,
                        &self.openings.progress,
                    ) {
                        CompletionNext::NextLine(next_line)
                    } else {
                        CompletionNext::AllDone
                    }
                } else {
                    CompletionNext::AllDone
                }
            } else {
                CompletionNext::RepeatPractice(line)
            };

            let overlay_id = self.openings.next_anim_id;
            self.openings.next_anim_id = self.openings.next_anim_id.wrapping_add(1);
            let delay_ms = if completed_now {
                MASTERED_CELEBRATION_MS
            } else {
                SINGLE_RUN_CELEBRATION_MS
            };
            self.openings.completion_overlay = Some(CompletionOverlay {
                id: overlay_id,
                variation_name: line.variation.clone(),
                mastered: completed_now,
                clean_streak: streak,
                next_action,
            });

            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(delay_ms))
                    .await;
                let _ = this.update(cx, |app, cx| {
                    if app.openings.timer_epoch != epoch
                        || app.openings.screen != TrainerScreen::Lesson
                    {
                        return;
                    }
                    app.skip_completion_overlay(cx);
                });
            })
            .detach();
        }
    }

    // -----------------------------------------------------------------------
    // Drag & Click handlers (both Lesson & Explore)
    // -----------------------------------------------------------------------
    pub(super) fn begin_opening_drag(
        &mut self,
        square: Square,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.openings.menu_open = false;
        self.openings.suppress_deselect = None;
        self.drag_source = None;
        self.drag_start_position = None;
        self.drag_position = None;
        if self.openings.waiting_for_timer || self.openings.completion_overlay.is_some() {
            return;
        }
        if let Some(explore) = &mut self.openings.explore {
            let board = explore.current_board();
            if board.color_on(square) == Some(board.side_to_move()) {
                let was_selected = explore.selected_square == Some(square);
                self.drag_source = Some(square);
                self.drag_start_position = Some(position);
                explore.selected_square = Some(square);
                if !was_selected {
                    self.openings.suppress_deselect = Some(square);
                }
                cx.notify();
            }
            return;
        }
        let Some(line) = self.openings.current_line() else {
            return;
        };
        if !self.openings.session.is_player_turn(line) {
            return;
        }
        let board = self.openings.session.current_board(line);
        if board.color_on(square) == Some(self.openings.session.player_color) {
            let was_selected = self.openings.selected_square == Some(square);
            self.drag_source = Some(square);
            self.drag_start_position = Some(position);
            self.openings.selected_square = Some(square);
            if !was_selected {
                self.openings.suppress_deselect = Some(square);
            }
            cx.notify();
        }
    }

    pub(super) fn finish_opening_drag(&mut self, destination: Square, cx: &mut Context<Self>) {
        let Some(source) = self.drag_source.take() else {
            return;
        };
        self.drag_start_position = None;
        self.drag_position = None;
        if source == destination {
            cx.notify();
            return;
        }
        self.openings.suppress_deselect = None;
        if self.openings.explore.is_some() {
            self.play_explore_move(source, destination, false, cx);
            return;
        }
        self.attempt_opening_move(source, destination, false, cx);
    }

    fn attempt_opening_move(
        &mut self,
        source: Square,
        destination: Square,
        animate: bool,
        cx: &mut Context<Self>,
    ) {
        if self.openings.waiting_for_timer || self.openings.completion_overlay.is_some() {
            return;
        }
        let Some(line) = self.openings.current_line() else {
            return;
        };
        let ply_before = self.openings.session.current_ply;
        let board_before = self.openings.session.current_board(line);
        // Reject illegal chess moves silently (don't count as opening mistakes).
        let is_legal = MoveGen::new_legal(&board_before)
            .any(|mv| mv.get_source() == source && mv.get_dest() == destination);
        if !is_legal {
            self.openings.selected_square = None;
            cx.notify();
            return;
        }

        match self
            .openings
            .session
            .check_player_move(line, source, destination, None)
        {
            MoveCheckResult::Correct { mv } => {
                self.openings.selected_square = None;
                self.openings.status_override = None;
                self.openings.mistake_flash = None;
                self.openings.why_explanation = None;
                self.openings.cancel_why();
                if let (Some(&before), Some(&after)) = (
                    line.positions.get(ply_before),
                    line.positions.get(ply_before + 1),
                ) {
                    audio::play(move_sound(before, mv, after));
                    if animate {
                        self.trigger_slide_animation(mv, before, false, cx);
                    }
                }
                self.start_lesson_eval(cx);
                if self.openings.session.is_finished(line) {
                    self.handle_line_finished(line, cx);
                } else {
                    self.schedule_opponent_reply(cx);
                }
            }
            MoveCheckResult::Wrong { .. } => {
                self.openings.selected_square = None;
                let msg = self
                    .openings
                    .session
                    .last_feedback
                    .clone()
                    .unwrap_or_else(|| "Try again".into());
                self.openings.status_override = Some((msg, true));
                self.show_mistake_on_board(source, destination, board_before, cx);
            }
            MoveCheckResult::NotYourTurn | MoveCheckResult::Finished => {
                self.openings.selected_square = None;
            }
        }
        cx.notify();
    }

    pub(super) fn click_opening_square(&mut self, square: Square, cx: &mut Context<Self>) {
        self.openings.menu_open = false;
        let suppress = self.openings.suppress_deselect.take() == Some(square);
        if self.openings.waiting_for_timer || self.openings.completion_overlay.is_some() {
            return;
        }
        if let Some(explore) = &self.openings.explore {
            let board = explore.current_board();
            if let Some(source) = explore.selected_square {
                if source == square {
                    if !suppress {
                        if let Some(ex) = &mut self.openings.explore {
                            ex.selected_square = None;
                        }
                        cx.notify();
                    }
                    return;
                }
                if board.color_on(square) == Some(board.side_to_move()) {
                    if let Some(ex) = &mut self.openings.explore {
                        ex.selected_square = Some(square);
                    }
                    cx.notify();
                    return;
                }
                self.play_explore_move(source, square, true, cx);
            } else if board.color_on(square) == Some(board.side_to_move()) {
                if let Some(ex) = &mut self.openings.explore {
                    ex.selected_square = Some(square);
                }
                cx.notify();
            }
            return;
        }

        let Some(line) = self.openings.current_line() else {
            return;
        };
        if !self.openings.session.is_player_turn(line) {
            return;
        }
        let board = self.openings.session.current_board(line);
        let player_color = self.openings.session.player_color;

        if let Some(source) = self.openings.selected_square {
            if source == square {
                if !suppress {
                    self.openings.selected_square = None;
                    cx.notify();
                }
                return;
            }
            if board.color_on(square) == Some(player_color) {
                self.openings.selected_square = Some(square);
                cx.notify();
                return;
            }
            self.attempt_opening_move(source, square, true, cx);
        } else if board.color_on(square) == Some(player_color) {
            self.openings.selected_square = Some(square);
            cx.notify();
        }
    }

    pub(super) fn openings_view(
        &self,
        board_size: f32,
        right_width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match self.openings.screen {
            TrainerScreen::Home => self.openings_home_view(cx).into_any_element(),
            TrainerScreen::Lesson => self
                .openings_lesson_view(board_size, right_width, cx)
                .into_any_element(),
            TrainerScreen::Tree => self.openings_tree_view(cx).into_any_element(),
        }
    }

}

pub(super) fn eval_cp_for_side(analysis: &engine::Analysis, side: Color) -> i32 {
    let white_cp = if let Some(mate) = analysis.white_mate_in {
        if mate > 0 { 1000 } else { -1000 }
    } else if let Some(term) = analysis.terminal {
        match term {
            engine::TerminalResult::WhiteWins => 1000,
            engine::TerminalResult::BlackWins => -1000,
            engine::TerminalResult::Draw => 0,
        }
    } else {
        analysis.white_score_cp.unwrap_or(0)
    };
    if side == Color::White {
        white_cp
    } else {
        -white_cp
    }
}

pub(super) fn color_label(color: Color) -> &'static str {
    match color {
        Color::White => "White",
        Color::Black => "Black",
    }
}

pub(super) fn square_top_left(sq: Square, sq_size: f32, flipped: bool) -> (f32, f32) {
    let col = if flipped {
        7 - sq.get_file().to_index()
    } else {
        sq.get_file().to_index()
    };
    let row = if flipped {
        sq.get_rank().to_index()
    } else {
        7 - sq.get_rank().to_index()
    };
    (col as f32 * sq_size, row as f32 * sq_size)
}

