use super::{
    ReviewApp,
    arrows::{paint_arrow_oriented, parse_uci_move},
    blend_rgb,
    board::piece_token,
    move_sound, theme,
};
use crate::{
    audio, engine, game,
    opening_trainer::{
        CLEAN_RUNS_TO_COMPLETE, MoveCheckResult, OpeningLine, OpeningTree, POPULAR_OPENINGS,
        ProgressStore, TrainerMode, TrainerSession, uci_move,
    },
};
use chess::{Board, ChessMove, Color, File, MoveGen, Piece, Rank, Square};
use gpui::{
    Animation, AnimationExt, Context, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, PathBuilder, Pixels, Point, SharedString,
    StatefulInteractiveElement, Styled, canvas, div, ease_in_out, point, px, relative, rgb, rgba,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const MOVE_ANIM_MS: u64 = 180;
const OPPONENT_DELAY_MS: u64 = 380;
const LEARN_TO_PRACTICE_DELAY_MS: u64 = 850;
const SINGLE_RUN_CELEBRATION_MS: u64 = 1100;
const MASTERED_CELEBRATION_MS: u64 = 1400;
const MISTAKE_DISPLAY_MS: u64 = 1000;
const GOOD_MOVE_MAX_CP_LOSS: i32 = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrainerScreen {
    Home,
    Lesson,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HomeFilter {
    All,
    White,
    Black,
    Eco(char),
}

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

#[derive(Clone, Debug)]
struct SlideAnimation {
    id: u64,
    mv: ChessMove,
    piece: Piece,
    side: Color,
    is_return: bool,
}

#[derive(Clone, Debug)]
struct CompletionOverlay {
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

#[derive(Clone, Debug)]
struct ExploreState {
    origin_moves: Vec<ChessMove>,
    origin_board: Board,
    moves: Vec<ChessMove>,
    positions: Vec<Board>,
    selected_square: Option<Square>,
}

impl ExploreState {
    fn current_board(&self) -> Board {
        *self.positions.last().unwrap_or(&self.origin_board)
    }

    fn last_move(&self) -> Option<ChessMove> {
        self.moves.last().copied()
    }

    fn full_path_uci(&self) -> String {
        self.origin_moves
            .iter()
            .chain(self.moves.iter())
            .map(uci_move)
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn all_uci_moves(&self) -> Vec<String> {
        self.origin_moves
            .iter()
            .chain(self.moves.iter())
            .map(uci_move)
            .collect()
    }
}

pub(super) struct OpeningTrainerState {
    pub tree: &'static OpeningTree,
    pub progress: ProgressStore,
    pub session: TrainerSession,
    screen: TrainerScreen,
    active_family: Option<String>,
    pub search_query: String,
    pub search_focused: bool,
    home_filter: HomeFilter,
    home_show_all: bool,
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
            search_query: String::new(),
            search_focused: false,
            home_filter: HomeFilter::All,
            home_show_all: false,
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

    fn toggle_home_family_color(&mut self, family: &str, cx: &mut Context<Self>) {
        let current = self.openings.progress.preferred_color(family);
        self.openings.progress.set_preferred_color(family, !current);
        self.openings.progress.save_to_disk();
        cx.notify();
    }

    fn set_home_filter(&mut self, filter: HomeFilter, cx: &mut Context<Self>) {
        self.openings.home_filter = filter;
        self.openings.home_show_all = false;
        cx.notify();
    }

    fn open_family_lesson(&mut self, family: &str, cx: &mut Context<Self>) {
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

    fn return_to_openings_home(&mut self, cx: &mut Context<Self>) {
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

    fn switch_lesson_side(&mut self, cx: &mut Context<Self>) {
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

    fn toggle_lesson_eval_bar(&mut self, cx: &mut Context<Self>) {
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

    fn restart_opening_line(&mut self, cx: &mut Context<Self>) {
        self.openings.menu_open = false;
        let mode = self.openings.session.mode;
        if let Some(line) = self.openings.current_line() {
            self.start_guided_line(line, mode, cx);
        }
    }

    fn next_opening_line(&mut self, cx: &mut Context<Self>) {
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

    fn reveal_opening_hint(&mut self, cx: &mut Context<Self>) {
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

    fn toggle_line_details(&mut self, cx: &mut Context<Self>) {
        self.openings.line_details_expanded = !self.openings.line_details_expanded;
        cx.notify();
    }

    fn bottom_line_primary_action(&mut self, cx: &mut Context<Self>) {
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
    fn start_lesson_eval(&mut self, cx: &mut Context<Self>) {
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
    // 3. Explore Sidelines
    // -----------------------------------------------------------------------
    fn enter_explore_mode(&mut self, cx: &mut Context<Self>) {
        if self.openings.waiting_for_timer || self.openings.completion_overlay.is_some() {
            return;
        }
        // Disabled during active Practice run so it never pollutes a clean streak.
        if self.openings.session.mode == TrainerMode::Practice {
            return;
        }
        let Some(line) = self.openings.current_line() else {
            return;
        };
        self.openings.cancel_why();
        self.openings.mistake_flash = None;
        self.openings.why_explanation = None;
        self.openings.selected_square = None;
        self.drag_source = None;
        self.drag_start_position = None;
        self.drag_position = None;

        let ply = self.openings.session.current_ply;
        let origin_board = self.openings.session.current_board(line);
        self.openings.explore = Some(ExploreState {
            origin_moves: line.moves[..ply].to_vec(),
            origin_board,
            moves: Vec::new(),
            positions: vec![origin_board],
            selected_square: None,
        });
        self.start_lesson_eval(cx);
        cx.notify();
    }

    fn exit_explore_mode(&mut self, cx: &mut Context<Self>) {
        if self.openings.explore.take().is_none() {
            return;
        }
        self.openings.slide_anim = None;
        self.drag_source = None;
        self.drag_start_position = None;
        self.drag_position = None;
        self.start_lesson_eval(cx);
        cx.notify();
    }

    fn explore_undo(&mut self, cx: &mut Context<Self>) {
        let Some(explore) = &mut self.openings.explore else {
            return;
        };
        if explore.moves.pop().is_some() {
            explore.positions.pop();
            explore.selected_square = None;
            self.start_lesson_eval(cx);
            cx.notify();
        }
    }

    fn explore_reset(&mut self, cx: &mut Context<Self>) {
        let Some(explore) = &mut self.openings.explore else {
            return;
        };
        explore.moves.clear();
        explore.positions.truncate(1);
        explore.selected_square = None;
        self.start_lesson_eval(cx);
        cx.notify();
    }

    fn play_explore_move(
        &mut self,
        source: Square,
        destination: Square,
        animate: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(explore) = &mut self.openings.explore else {
            return false;
        };
        let board = explore.current_board();
        let Some(chosen) = MoveGen::new_legal(&board)
            .find(|mv| mv.get_source() == source && mv.get_dest() == destination)
        else {
            return false;
        };
        let chosen = if chosen.get_promotion().is_some() {
            ChessMove::new(source, destination, Some(Piece::Queen))
        } else {
            chosen
        };
        let next_board = board.make_move_new(chosen);
        audio::play(move_sound(board, chosen, next_board));
        explore.moves.push(chosen);
        explore.positions.push(next_board);
        explore.selected_square = None;
        if animate {
            self.trigger_slide_animation(chosen, board, false, cx);
        }
        self.start_lesson_eval(cx);
        cx.notify();
        true
    }

    /// Returns named book continuations from the current Explore position.
    fn explore_book_continuations(&self) -> Vec<(ChessMove, String, String)> {
        let Some(explore) = &self.openings.explore else {
            return Vec::new();
        };
        let path = explore.full_path_uci();
        let Some(node) = self.openings.tree.node_by_path(&path) else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for &child_idx in node.children.values().take(6) {
            let child = &self.openings.tree.nodes[child_idx];
            let Some(mv) = child.mv else { continue };
            let name = child
                .line_ids
                .first()
                .and_then(|id| self.openings.tree.line_by_id(id))
                .map(|l| format!("{} · {}", l.eco, l.variation))
                .unwrap_or_default();
            items.push((mv, child.san.clone(), name));
        }
        items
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

    fn ask_why_mistake(&mut self, cx: &mut Context<Self>) {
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
                        let b_str = super::panels::real_eval_label(before);
                        let a_str = super::panels::real_eval_label(after);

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
    fn trigger_slide_animation(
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

    fn skip_completion_overlay(&mut self, cx: &mut Context<Self>) {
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
    fn begin_opening_drag(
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

    fn finish_opening_drag(&mut self, destination: Square, cx: &mut Context<Self>) {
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

    fn click_opening_square(&mut self, square: Square, cx: &mut Context<Self>) {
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
        }
    }

    // -----------------------------------------------------------------------
    // Screen 1: Opening Trainer Home (full-width hub, 1-click access)
    // -----------------------------------------------------------------------
    fn openings_home_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(rgb(theme::ACCENT))
                                        .child("Continue →"),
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
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::ACCENT))
                                    .child("Resume →"),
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
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::ACCENT))
                                    .child("Start →"),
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

    // -----------------------------------------------------------------------
    // Screen 2: Guided Lesson (+ Completion, Eval Bar, Explore, Mistake/Why?)
    // -----------------------------------------------------------------------
    fn openings_lesson_view(
        &self,
        board_size: f32,
        right_width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(line) = self.openings.current_line() else {
            return self.openings_home_view(cx).into_any_element();
        };
        let session = &self.openings.session;
        let flipped = session.player_color == Color::Black;
        let exploring = self.openings.explore.is_some();
        let piece_size = board_size / 8.0 * 0.93;
        let board = self
            .openings
            .active_display_board()
            .unwrap_or_else(|| session.current_board(line));
        let progress = self.openings.progress.get(&line.id, session.player_color);
        let family_lines = self.openings.tree.lines_in_family(&line.family);
        let family_done = family_lines
            .iter()
            .filter(|l| self.openings.progress.is_completed(&l.id, session.player_color))
            .count();
        let family_frac = if family_lines.is_empty() {
            0.0
        } else {
            family_done as f32 / family_lines.len() as f32
        };

        let last_move = if let Some(explore) = &self.openings.explore {
            explore.last_move()
        } else {
            session
                .current_ply
                .checked_sub(1)
                .and_then(|i| line.moves.get(i))
                .copied()
        };
        let mistake_on_board = self
            .openings
            .mistake_flash
            .as_ref()
            .filter(|f| f.showing_on_board);
        let active_selected = if let Some(explore) = &self.openings.explore {
            explore.selected_square
        } else {
            self.openings.selected_square
        };
        let hint_move = if exploring {
            None
        } else {
            session.visible_hint_move(line)
        };
        let anim_dest = self
            .openings
            .slide_anim
            .as_ref()
            .filter(|a| !a.is_return)
            .map(|a| a.mv.get_dest());
        let anim_return_src = self
            .openings
            .slide_anim
            .as_ref()
            .filter(|a| a.is_return)
            .map(|a| a.mv.get_dest());

        let mut grid = div()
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
                let rank_idx = if flipped { row } else { 7 - row };
                let file_idx = if flipped { 7 - col } else { col };
                let square =
                    Square::make_square(Rank::from_index(rank_idx), File::from_index(file_idx));
                let light = (rank_idx + file_idx) % 2 == 1;
                let base_color = if light {
                    theme::BOARD_LIGHT
                } else {
                    theme::BOARD_DARK
                };
                let is_selected = active_selected == Some(square);
                let is_last =
                    last_move.is_some_and(|mv| mv.get_source() == square || mv.get_dest() == square);
                let is_mistake_sq = mistake_on_board
                    .is_some_and(|f| f.source == square || f.dest == square);
                let square_color = if is_mistake_sq {
                    blend_rgb(base_color, 0xc94a42, 0.72)
                } else if is_selected {
                    theme::BOARD_HIGHLIGHT
                } else if is_last {
                    blend_rgb(base_color, theme::BOARD_HIGHLIGHT, 0.42)
                } else {
                    base_color
                };
                let hide_for_drag =
                    self.drag_source == Some(square) && self.drag_position.is_some();
                let hide_for_anim = anim_dest == Some(square) || anim_return_src == Some(square);
                let cell = match (board.piece_on(square), board.color_on(square)) {
                    _ if hide_for_drag || hide_for_anim => div().into_any_element(),
                    (Some(piece), Some(side)) => {
                        piece_token(piece, side, piece_size).into_any_element()
                    }
                    _ => div().into_any_element(),
                };
                let is_dragging = self.drag_position.is_some();
                let mut sq_div = div()
                    .id(SharedString::from(format!("op-sq-{square}")))
                    .relative()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(square_color));
                sq_div = if is_dragging {
                    sq_div.cursor_grabbing()
                } else {
                    sq_div.cursor_pointer()
                };
                sq_div = sq_div
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, event: &MouseDownEvent, _, cx| {
                            app.begin_opening_drag(square, event.position, cx)
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |app, _, _, cx| app.finish_opening_drag(square, cx)),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.click_opening_square(square, cx);
                    }))
                    .child(cell);

                // Red × badge on wrong move destination square.
                if mistake_on_board.is_some_and(|f| f.dest == square) {
                    let badge = (board_size / 8.0 * 0.36).clamp(16.0, 26.0);
                    sq_div = sq_div.child(
                        div()
                            .absolute()
                            .top(px(2.0))
                            .right(px(2.0))
                            .w(px(badge))
                            .h(px(badge))
                            .rounded_full()
                            .bg(rgb(0xc93b32))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(0xffffff))
                            .child("×"),
                    );
                }
                rank_row = rank_row.child(sq_div);
            }
            grid = grid.child(rank_row);
        }

        // Smooth 180ms sliding piece overlay (also handles reverse return slide after mistake!).
        if let Some(anim) = &self.openings.slide_anim {
            let sq_size = board_size / 8.0;
            let (sx, sy) = square_top_left(anim.mv.get_source(), sq_size, flipped);
            let (ex, ey) = square_top_left(anim.mv.get_dest(), sq_size, flipped);
            let offset_pad = (sq_size - piece_size) / 2.0;
            grid = grid.child(
                div()
                    .absolute()
                    .left(px(sx + offset_pad))
                    .top(px(sy + offset_pad))
                    .w(px(piece_size))
                    .h(px(piece_size))
                    .child(piece_token(anim.piece, anim.side, piece_size))
                    .with_animation(
                        format!("op-slide-{}", anim.id),
                        Animation::new(Duration::from_millis(MOVE_ANIM_MS)).with_easing(ease_in_out),
                        move |el, phase| {
                            el.left(px(sx + (ex - sx) * phase + offset_pad))
                                .top(px(sy + (ey - sy) * phase + offset_pad))
                        },
                    ),
            );
        }

        // Gather arrows (hint arrow in Lesson; book continuations + engine best in Explore; reply arrow in "Why?").
        let book_continuations = self.explore_book_continuations();
        let engine_best_uci = self
            .openings
            .lesson_eval
            .as_ref()
            .and_then(|e| e.candidates.first())
            .map(|c| c.best_move.clone());
        let engine_best_arrow = engine_best_uci.as_deref().and_then(parse_uci_move);
        let why_reply_arrow = self
            .openings
            .why_explanation
            .as_ref()
            .and_then(|w| w.reply_arrow);

        let mut overlay_arrows: Vec<(Square, Square, gpui::Rgba)> = Vec::new();
        if exploring {
            for (mv, _, _) in &book_continuations {
                overlay_arrows.push((mv.get_source(), mv.get_dest(), rgba(0x5288c499)));
            }
            if let Some((s, d)) = engine_best_arrow {
                overlay_arrows.push((s, d, rgba(0x4ccf82dd)));
            }
        } else {
            if let Some(hint) = hint_move {
                overlay_arrows.push((hint.get_source(), hint.get_dest(), rgba(0x4ccf82dd)));
            }
            if let Some((s, d)) = why_reply_arrow {
                overlay_arrows.push((s, d, rgba(0xd9534fcc)));
            }
        }
        if !overlay_arrows.is_empty() {
            grid = grid.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        for &(from, to, color) in &overlay_arrows {
                            paint_arrow_oriented(window, bounds, from, to, color, flipped);
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        }

        // 1. Completion overlay (ring filling + green check + confetti on mastered; subtle check on single run).
        if let Some(overlay) = &self.openings.completion_overlay {
            grid = grid.child(self.completion_overlay_element(overlay, cx));
        }

        // 2. Live evaluation bar beside the board (flips with the board!).
        let eval_bar_el = if self.openings.show_eval_bar {
            Some(self.lesson_eval_bar(board_size, flipped))
        } else {
            None
        };

        // Top lesson header matching mockup: cream bordered Back, large title + subtitle,
        // Practice Progress bar + ratio, and bordered ⋯ menu button.
        let mut menu_wrap = div().relative().child(
            div()
                .id("ot-lesson-menu-btn")
                .w(px(34.0))
                .h(px(32.0))
                .rounded_lg()
                .bg(rgb(theme::ROW_ALT))
                .border_1()
                .border_color(rgb(theme::CARD_BORDER))
                .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(theme::TEXT_PRIMARY))
                .cursor_pointer()
                .on_click(cx.listener(|app, _, _, cx| {
                    app.openings.menu_open = !app.openings.menu_open;
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child("⋯"),
        );
        if self.openings.menu_open {
            let eval_label = if self.openings.show_eval_bar {
                "Hide eval bar"
            } else {
                "Show eval bar"
            };
            menu_wrap = menu_wrap.child(
                div()
                    .absolute()
                    .top(px(38.0))
                    .right_0()
                    .w(px(176.0))
                    .rounded_lg()
                    .overflow_hidden()
                    .bg(rgb(theme::CARD_BG))
                    .border_1()
                    .border_color(rgb(theme::CARD_BORDER))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .child(menu_item("Switch side", "ot-menu-switch", cx, |app, cx| {
                        app.switch_lesson_side(cx)
                    }))
                    .child(menu_item(eval_label, "ot-menu-eval", cx, |app, cx| {
                        app.toggle_lesson_eval_bar(cx)
                    }))
                    .child(
                        menu_item("Restart line", "ot-menu-restart", cx, |app, cx| {
                            app.restart_opening_line(cx)
                        }),
                    )
                    .child(menu_item("Next line", "ot-menu-next", cx, |app, cx| {
                        app.next_opening_line(cx)
                    })),
            );
        }

        let top_bar = div()
            .flex_shrink_0()
            .w_full()
            .px_6()
            .py_3()
            .bg(rgb(theme::CARD_BG))
            .border_b_1()
            .border_color(rgb(theme::CARD_DIVIDER))
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .min_w(px(0.0))
                    .child(
                        div()
                            .id("ot-back-btn")
                            .flex_shrink_0()
                            .px_3()
                            .py(px(6.0))
                            .rounded_lg()
                            .bg(rgb(theme::ROW_ALT))
                            .border_1()
                            .border_color(rgb(theme::CARD_BORDER))
                            .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.return_to_openings_home(cx);
                            }))
                            .child("← Back"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .truncate()
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child(line.family.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .child(format!(
                                        "{} · {} · {}",
                                        line.eco,
                                        line.variation,
                                        color_label(session.player_color)
                                    )),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_4()
                                    .text_xs()
                                    .child(
                                        div()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(theme::TEXT_SECONDARY))
                                            .child("Practice Progress"),
                                    )
                                    .child(
                                        div()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::TEXT_PRIMARY))
                                            .child(format!("{} / {}", family_done, family_lines.len())),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(176.0))
                                    .h(px(7.0))
                                    .rounded_full()
                                    .bg(rgb(theme::SURFACE_MUTED))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(family_frac.clamp(0.0, 1.0)))
                                            .rounded_full()
                                            .bg(rgb(theme::ACCENT)),
                                    ),
                            ),
                    )
                    .child(menu_wrap),
            );

        // Rank coordinates (left of board) and file coordinates (below board).
        let rank_labels = div()
            .h(px(board_size))
            .w(px(16.0))
            .flex()
            .flex_col()
            .children((0..8).map(|row| {
                let rank_idx = if flipped { row } else { 7 - row };
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(format!("{}", rank_idx + 1))
            }));
        let file_labels = div()
            .w(px(board_size))
            .h(px(20.0))
            .flex()
            .children((0..8).map(|col| {
                let file_idx = if flipped { 7 - col } else { col };
                let ch = (b'a' + file_idx as u8) as char;
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(ch.to_string())
            }));

        let board_and_coords = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(div().flex().items_center().gap(px(6.0)).child(rank_labels).child(grid))
            .child(div().flex().child(div().w(px(22.0))).child(file_labels));

        let mut board_card_inner = div().flex().items_start().gap_3();
        if let Some(eval_bar) = eval_bar_el {
            board_card_inner = board_card_inner.child(eval_bar);
        }
        board_card_inner = board_card_inner.child(board_and_coords);

        let board_card = div()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .p_4()
            .rounded_2xl()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
            .flex()
            .items_center()
            .justify_center()
            .child(board_card_inner);

        let primary_card = if exploring {
            self.explore_side_panel(book_continuations, engine_best_uci, cx)
                .into_any_element()
        } else {
            self.lesson_side_panel(line, &progress, family_done, family_lines.len(), cx)
                .into_any_element()
        };
        let details_card = self.line_details_card(line, cx);

        let right_column = div()
            .id("ot-right-col")
            .flex_shrink_0()
            .w(px(right_width))
            .h_full()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_4()
            .child(primary_card)
            .child(details_card);

        let bottom_line_card = self.bottom_line_card(line, cx);

        div()
            .id("ot-lesson-page")
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .h_full()
            .flex()
            .flex_col()
            .on_click(cx.listener(|app, _, _, cx| {
                if app.openings.menu_open {
                    app.openings.menu_open = false;
                    cx.notify();
                }
            }))
            .child(top_bar)
            .child(
                div()
                    .id("ot-lesson-body")
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .px_5()
                    .py_4()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .min_h(px(0.0))
                            .w_full()
                            .flex()
                            .items_stretch()
                            .gap_4()
                            .child(board_card)
                            .child(right_column),
                    )
                    .child(div().flex_shrink_0().w_full().child(bottom_line_card)),
            )
            .into_any_element()
    }

    fn lesson_eval_bar(&self, board_size: f32, flipped: bool) -> impl IntoElement {
        let white_adv = self
            .openings
            .lesson_eval
            .as_ref()
            .map_or(self.openings.lesson_eval_from, engine::Analysis::white_advantage);
        let from_adv = self.openings.lesson_eval_from;
        let score_text = self
            .openings
            .lesson_eval
            .as_ref()
            .map(super::panels::real_eval_label)
            .unwrap_or_else(|| "--".into());
        let anim_id = format!("ot-eval-bar-{}", self.openings.lesson_eval_anim_id);

        // Capsule bar height leaves room for the floating score pill above it.
        let pill_area_h = 22.0;
        let bar_h = (board_size - pill_area_h).max(160.0);

        // Standard: White at bottom, Black at top. Flipped (playing Black): White at top, Black at bottom.
        let (top_color, bottom_color, top_frac_from, top_frac_to) = if flipped {
            (theme::EVAL_WHITE, theme::EVAL_BLACK, from_adv, white_adv)
        } else {
            (
                theme::EVAL_BLACK,
                theme::EVAL_WHITE,
                1.0 - from_adv,
                1.0 - white_adv,
            )
        };

        div()
            .w(px(38.0))
            .h(px(board_size))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.0))
            .child(
                div()
                    .px(px(5.0))
                    .py(px(2.0))
                    .rounded_md()
                    .bg(rgb(theme::ROW_ALT))
                    .border_1()
                    .border_color(rgb(theme::CARD_BORDER))
                    .text_xs()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .child(score_text),
            )
            .child(
                div()
                    .relative()
                    .w(px(22.0))
                    .h(px(bar_h))
                    .rounded_full()
                    .overflow_hidden()
                    .border_1()
                    .border_color(rgb(theme::CARD_BORDER))
                    .bg(rgb(bottom_color))
                    .child(
                        div()
                            .id("ot-eval-top-seg")
                            .w_full()
                            .h(px(bar_h * top_frac_from))
                            .bg(rgb(top_color))
                            .with_animation(
                                anim_id,
                                Animation::new(Duration::from_millis(320)).with_easing(ease_in_out),
                                move |el, phase| {
                                    let f = top_frac_from + (top_frac_to - top_frac_from) * phase;
                                    el.h(px(bar_h * f))
                                },
                            ),
                    ),
            )
    }

    fn completion_overlay_element(
        &self,
        overlay: &CompletionOverlay,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mastered = overlay.mastered;
        let anim_id = overlay.id;
        let variation = overlay.variation_name.clone();
        let subtitle = if mastered {
            "Mastered!".to_string()
        } else if overlay.clean_streak > 0 {
            format!("Clean run {}/{CLEAN_RUNS_TO_COMPLETE}", overlay.clean_streak)
        } else {
            "Good run — try again cleanly".to_string()
        };

        let ring_canvas = div()
            .w(px(110.0))
            .h(px(110.0))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(110.0))
                    .h(px(110.0))
                    .with_animation(
                        format!("ot-comp-ring-{anim_id}"),
                        Animation::new(Duration::from_millis(if mastered { 750 } else { 450 }))
                            .with_easing(ease_in_out),
                        move |el, phase| {
                            el.child(
                                canvas(
                                    |_, _, _| (),
                                    move |bounds, _, window, _| {
                                        let cx =
                                            bounds.origin.x.as_f32() + bounds.size.width.as_f32() / 2.0;
                                        let cy = bounds.origin.y.as_f32()
                                            + bounds.size.height.as_f32() / 2.0;
                                        let r = 38.0;
                                        let segs = 32;

                                        // Confetti burst on mastered completion.
                                        if mastered {
                                            let colors: [u32; 5] = [
                                                0x3b8a36ff,
                                                0xd4af58ff,
                                                0x5cb85cff,
                                                0xf5efe2ff,
                                                0x7cb074ff,
                                            ];
                                            for i in 0..14 {
                                                let ang =
                                                    std::f32::consts::TAU * i as f32 / 14.0;
                                                let dist = r * 0.6 + phase * 38.0;
                                                let px_c = cx + ang.cos() * dist;
                                                let py_c = cy + ang.sin() * dist;
                                                let sz = 3.5 * (1.0 - phase * 0.45);
                                                let mut dot = PathBuilder::fill();
                                                dot.add_polygon(
                                                    &[
                                                        point(px(px_c - sz), px(py_c - sz)),
                                                        point(px(px_c + sz), px(py_c - sz)),
                                                        point(px(px_c + sz), px(py_c + sz)),
                                                        point(px(px_c - sz), px(py_c + sz)),
                                                    ],
                                                    true,
                                                );
                                                if let Ok(path) = dot.build() {
                                                    window.paint_path(
                                                        path,
                                                        rgba(colors[i % colors.len()]),
                                                    );
                                                }
                                            }
                                        }

                                        let track_pts: Vec<_> = (0..segs)
                                            .map(|i| {
                                                let a = std::f32::consts::TAU * i as f32 / segs as f32;
                                                point(px(cx + a.cos() * r), px(cy + a.sin() * r))
                                            })
                                            .collect();
                                        let mut track = PathBuilder::stroke(px(5.0));
                                        track.add_polygon(&track_pts, true);
                                        if let Ok(path) = track.build() {
                                            window.paint_path(path, rgba(0xdbe5daff));
                                        }

                                        let target_frac = if mastered { 1.0 } else { 0.5 };
                                        let frac = (phase * target_frac).clamp(0.01, 1.0);
                                        let steps = ((segs as f32 * frac).ceil() as usize).max(2);
                                        let mut arc = PathBuilder::stroke(px(5.0));
                                        for i in 0..=steps {
                                            let t = (i as f32 / steps as f32) * frac;
                                            let a = -std::f32::consts::FRAC_PI_2
                                                + std::f32::consts::TAU * t;
                                            let p = point(px(cx + a.cos() * r), px(cy + a.sin() * r));
                                            if i == 0 {
                                                arc.move_to(p);
                                            } else {
                                                arc.line_to(p);
                                            }
                                        }
                                        if let Ok(path) = arc.build() {
                                            window.paint_path(path, rgba(0x2e8540ff));
                                        }
                                    },
                                )
                                .size_full(),
                            )
                        },
                    ),
            )
            .child(
                div()
                    .absolute()
                    .text_3xl()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(0x2e8540))
                    .child("✓"),
            );

        div()
            .id("ot-completion-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(rgba(0x10282088))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(|app, _, _, cx| {
                cx.stop_propagation();
                app.skip_completion_overlay(cx);
            }))
            .child(
                div()
                    .px_8()
                    .py_6()
                    .rounded_2xl()
                    .bg(rgb(theme::CARD_BG))
                    .border_1()
                    .border_color(rgb(theme::SAGE_SELECTED_BORDER))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(ring_canvas)
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(subtitle),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(variation),
                    ),
            )
    }

    fn lesson_side_panel(
        &self,
        line: &OpeningLine,
        progress: &crate::opening_trainer::LineProgress,
        family_done: usize,
        family_total: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let session = &self.openings.session;
        let (instruction, subtitle, is_error) = if let Some((msg, err)) = &self.openings.status_override {
            let sub = if *err {
                "Try again, or tap Why? to see the engine reply."
            } else {
                "Follow the highlighted arrow to continue."
            };
            (msg.clone(), sub, *err)
        } else if self.openings.opening_all_done {
            (
                "Opening complete!".into(),
                "Every variation in this opening is mastered.",
                false,
            )
        } else if !session.is_player_turn(line) {
            (
                "Opponent's turn…".into(),
                "Watch the reply before making your next move.",
                false,
            )
        } else if session.mode == TrainerMode::Learn {
            (
                "Play the highlighted move".into(),
                "Follow the arrow to learn this line step by step.",
                false,
            )
        } else {
            (
                "Play from memory".into(),
                "Reproduce the next move in this opening line from memory.",
                false,
            )
        };

        let phase_label = if self.openings.opening_all_done || progress.completed {
            "Mastered"
        } else if session.mode == TrainerMode::Learn {
            "Learn"
        } else {
            "Practice"
        };

        let can_hint = session.mode == TrainerMode::Practice
            && !self.openings.waiting_for_timer
            && session.is_player_turn(line);
        let can_explore = session.mode != TrainerMode::Practice
            && !self.openings.waiting_for_timer
            && self.openings.completion_overlay.is_none();
        let has_mistake = self.openings.mistake_flash.is_some();

        let mut hint_btn = div()
            .id("ot-hint-btn")
            .flex_1()
            .py(px(10.0))
            .rounded_lg()
            .bg(rgb(if can_hint {
                theme::ACCENT
            } else {
                theme::SURFACE_MUTED
            }))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .text_xs()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(if can_hint {
                theme::ACCENT_TEXT
            } else {
                theme::TEXT_MUTED
            }))
            .child(if can_hint { "Hint" } else { "Hint" });
        if can_hint {
            hint_btn = hint_btn
                .hover(|s| s.bg(rgb(theme::ACCENT_HOVER)))
                .cursor_pointer()
                .on_click(cx.listener(|app, _, _, cx| app.reveal_opening_hint(cx)));
        }

        let mut explore_btn = div()
            .id("ot-explore-btn")
            .flex_1()
            .py(px(10.0))
            .rounded_lg()
            .border_1()
            .border_color(rgb(if can_explore {
                theme::CARD_BORDER
            } else {
                theme::CARD_DIVIDER
            }))
            .bg(rgb(if can_explore {
                theme::CARD_BG
            } else {
                theme::ROW_ALT
            }))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .text_xs()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(if can_explore {
                theme::TEXT_PRIMARY
            } else {
                theme::TEXT_MUTED
            }))
            .child("Explore");
        if can_explore {
            explore_btn = explore_btn
                .hover(|s| s.bg(rgb(theme::SAGE_SOFT)).border_color(rgb(theme::SAGE_SELECTED_BORDER)))
                .cursor_pointer()
                .on_click(cx.listener(|app, _, _, cx| app.enter_explore_mode(cx)));
        }

        let target_badge = div()
            .flex_shrink_0()
            .w(px(22.0))
            .h(px(22.0))
            .rounded_full()
            .border_2()
            .border_color(rgb(if is_error {
                theme::ERROR_TEXT
            } else {
                theme::ACCENT
            }))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(8.0))
                    .h(px(8.0))
                    .rounded_full()
                    .bg(rgb(if is_error {
                        theme::ERROR_TEXT
                    } else {
                        theme::ACCENT
                    })),
            );

        let mut panel = div()
            .w_full()
            .p_5()
            .rounded_2xl()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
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
                            .px(px(10.0))
                            .py(px(3.0))
                            .rounded_full()
                            .bg(rgb(theme::SAGE_SOFT))
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::ACCENT))
                            .child(phase_label),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(format!("{family_done} / {family_total}")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(target_badge)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(if is_error {
                                        theme::ERROR_TEXT
                                    } else {
                                        theme::TEXT_PRIMARY
                                    }))
                                    .child(instruction),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt(px(2.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .children((0..CLEAN_RUNS_TO_COMPLETE).map(|idx| {
                                let filled = progress.completed || idx < progress.clean_streak;
                                div()
                                    .w(px(18.0))
                                    .h(px(18.0))
                                    .rounded_full()
                                    .bg(rgb(if filled {
                                        theme::SAGE_SOFT
                                    } else {
                                        theme::ROW_ALT
                                    }))
                                    .border_1()
                                    .border_color(rgb(if filled {
                                        theme::ACCENT
                                    } else {
                                        theme::CARD_BORDER
                                    }))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme::ACCENT))
                                    .child(if filled { "✓" } else { "" })
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .child("Clean runs"),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(format!(
                                "{}/{}",
                                if progress.completed {
                                    CLEAN_RUNS_TO_COMPLETE
                                } else {
                                    progress.clean_streak
                                },
                                CLEAN_RUNS_TO_COMPLETE
                            )),
                    ),
            )
            .child(div().flex().gap_2().pt(px(2.0)).child(hint_btn).child(explore_btn));

        // 4. "Why?" button after a mistake.
        if has_mistake {
            if let Some(why) = &self.openings.why_explanation {
                let (bg, fg) = if why.loading {
                    (theme::ROW_ALT, theme::TEXT_MUTED)
                } else if why.is_good_move {
                    (theme::NOTICE_BG, theme::NOTICE_TEXT)
                } else {
                    (theme::ROW_ALT, theme::TEXT_PRIMARY)
                };
                panel = panel.child(
                    div()
                        .p_3()
                        .rounded_lg()
                        .bg(rgb(bg))
                        .border_1()
                        .border_color(rgb(theme::CARD_DIVIDER))
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(fg))
                        .child(why.message.clone()),
                );
            } else {
                panel = panel.child(
                    div()
                        .id("ot-why-btn")
                        .w_full()
                        .py(px(8.0))
                        .rounded_lg()
                        .bg(rgb(theme::ERROR_BG))
                        .hover(|s| s.bg(rgb(0xefd0ca)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(theme::ERROR_TEXT))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| app.ask_why_mistake(cx)))
                        .child("Why?"),
                );
            }
        }

        panel.into_any_element()
    }

    fn explore_side_panel(
        &self,
        book_moves: Vec<(ChessMove, String, String)>,
        engine_best_uci: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut book_section = div().flex().flex_col().gap_1();
        if book_moves.is_empty() {
            book_section = book_section.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("Out of book."),
            );
        } else {
            for (mv, san, name) in book_moves {
                let s = mv.get_source();
                let d = mv.get_dest();
                book_section = book_section.child(
                    div()
                        .id(SharedString::from(format!("ot-exp-book-{san}")))
                        .px_2()
                        .py(px(5.0))
                        .rounded_md()
                        .bg(rgb(theme::ROW_ALT))
                        .hover(|st| st.bg(rgb(theme::SAGE_SOFT)))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.play_explore_move(s, d, true, cx);
                        }))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb(theme::TEXT_PRIMARY))
                                .child(san),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(name),
                        ),
                );
            }
        }

        let engine_best_el = if let Some(uci) = engine_best_uci {
            let arrow = parse_uci_move(&uci);
            let display_san = arrow
                .and_then(|(s, d)| {
                    let b = self.openings.explore.as_ref()?.current_board();
                    MoveGen::new_legal(&b)
                        .find(|m| m.get_source() == s && m.get_dest() == d)
                        .map(|m| game::san_for_move(&b, m))
                })
                .unwrap_or_else(|| uci.clone());
            let mut chip = div()
                .id("ot-exp-engine-best")
                .px_3()
                .py(px(6.0))
                .rounded_md()
                .bg(rgb(theme::SAGE_SOFT))
                .hover(|st| st.bg(rgb(0xcce2c8)))
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(theme::ACCENT))
                .child("Engine best")
                .child(display_san);
            if let Some((s, d)) = arrow {
                chip = chip.cursor_pointer().on_click(cx.listener(move |app, _, _, cx| {
                    app.play_explore_move(s, d, true, cx);
                }));
            }
            chip.into_any_element()
        } else {
            div()
                .text_xs()
                .text_color(rgb(theme::TEXT_MUTED))
                .child("Evaluating…")
                .into_any_element()
        };

        div()
            .w_full()
            .p_5()
            .rounded_2xl()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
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
                            .px_2()
                            .py(px(2.0))
                            .rounded_full()
                            .bg(rgb(0xdde8f5))
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(0x285680))
                            .child("Exploring"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("No mistakes counted"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .id("ot-exp-undo")
                            .flex_1()
                            .py(px(6.0))
                            .rounded_md()
                            .bg(rgb(theme::SURFACE_MUTED))
                            .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| app.explore_undo(cx)))
                            .child("Undo"),
                    )
                    .child(
                        div()
                            .id("ot-exp-reset")
                            .flex_1()
                            .py(px(6.0))
                            .rounded_md()
                            .bg(rgb(theme::SURFACE_MUTED))
                            .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| app.explore_reset(cx)))
                            .child("Reset"),
                    ),
            )
            .child(engine_best_el)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child("Book continuations"),
                    )
                    .child(book_section),
            )
            .child(
                div()
                    .id("ot-exp-back")
                    .w_full()
                    .py_2()
                    .rounded_lg()
                    .bg(rgb(theme::ACCENT))
                    .hover(|s| s.bg(rgb(theme::ACCENT_HOVER)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::ACCENT_TEXT))
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| app.exit_explore_mode(cx)))
                    .child("Back to lesson"),
            )
            .into_any_element()
    }

    fn line_details_card(&self, line: &OpeningLine, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let expanded = self.openings.line_details_expanded;
        let player_color = self.openings.session.player_color;

        let mut card = div()
            .w_full()
            .p_5()
            .rounded_2xl()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .id("ot-line-details-toggle")
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| app.toggle_line_details(cx)))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child("Line Details"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(if expanded { "▴" } else { "▾" }),
                    ),
            );

        if expanded {
            let detail_row = |label: &'static str, value: String, extra_dot: bool| {
                let mut val = div().flex().items_center().gap_2().min_w(px(0.0));
                if extra_dot {
                    val = val.child(side_dot_clone(player_color));
                }
                val = val.child(
                    div()
                        .truncate()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child(value),
                );
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .py(px(4.0))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(label),
                    )
                    .child(val)
            };
            card = card.child(
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(theme::CARD_DIVIDER))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(detail_row("Opening", line.family.clone(), false))
                    .child(detail_row("Variation", line.variation.clone(), false))
                    .child(detail_row("ECO", line.eco.clone(), false))
                    .child(detail_row(
                        "Side to play",
                        color_label(player_color).to_string(),
                        true,
                    )),
            );
        }
        card
    }

    fn bottom_line_card(&self, line: &OpeningLine, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let session = &self.openings.session;
        let exploring = self.openings.explore.is_some();
        let total_plies = line.san_moves.len();
        let current_ply = session.current_ply;
        // In Practice mode, only show moves already played so upcoming answers are not spoiled.
        let visible_plies = if exploring {
            total_plies.min(current_ply)
        } else if session.mode == TrainerMode::Practice {
            current_ply
        } else {
            total_plies
        };

        let mut strip = div()
            .id("ot-bottom-line-strip")
            .flex_1()
            .min_w(px(0.0))
            .px_4()
            .py(px(9.0))
            .rounded_lg()
            .bg(rgb(theme::ROW_ALT))
            .border_1()
            .border_color(rgb(theme::CARD_DIVIDER))
            .flex()
            .items_center()
            .gap_3()
            .overflow_x_scroll();

        if visible_plies == 0 && !exploring {
            strip = strip.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(if session.mode == TrainerMode::Practice {
                        "Your moves will appear here as you play…"
                    } else {
                        "Start of line"
                    }),
            );
        } else {
            let mut idx = 0usize;
            while idx < visible_plies {
                let move_num = idx / 2 + 1;
                let w_san = line.san_moves[idx].clone();
                let w_is_last = idx + 1 == current_ply && !exploring;
                let w_is_future = idx >= current_ply && !exploring;
                let mut pair = div().flex_shrink_0().flex().items_center().gap(px(5.0));
                if idx % 2 == 0 {
                    pair = pair.child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(format!("{move_num}.")),
                    );
                }
                pair = pair.child(
                    div()
                        .px(px(4.0))
                        .py(px(1.0))
                        .rounded_sm()
                        .bg(rgb(if w_is_last {
                            theme::SAGE_SOFT
                        } else {
                            theme::ROW_ALT
                        }))
                        .text_xs()
                        .font_weight(if w_is_last {
                            gpui::FontWeight::BOLD
                        } else {
                            gpui::FontWeight::MEDIUM
                        })
                        .text_color(rgb(if w_is_future {
                            theme::TEXT_MUTED
                        } else {
                            theme::TEXT_PRIMARY
                        }))
                        .child(w_san),
                );
                if idx + 1 < visible_plies {
                    let b_san = line.san_moves[idx + 1].clone();
                    let b_is_last = idx + 2 == current_ply && !exploring;
                    let b_is_future = idx + 1 >= current_ply && !exploring;
                    pair = pair.child(
                        div()
                            .px(px(4.0))
                            .py(px(1.0))
                            .rounded_sm()
                            .bg(rgb(if b_is_last {
                                theme::SAGE_SOFT
                            } else {
                                theme::ROW_ALT
                            }))
                            .text_xs()
                            .font_weight(if b_is_last {
                                gpui::FontWeight::BOLD
                            } else {
                                gpui::FontWeight::MEDIUM
                            })
                            .text_color(rgb(if b_is_future {
                                theme::TEXT_MUTED
                            } else {
                                theme::TEXT_PRIMARY
                            }))
                            .child(b_san),
                    );
                }
                strip = strip.child(pair);
                idx += 2;
            }
            if session.mode == TrainerMode::Practice && current_ply < total_plies && !exploring {
                strip = strip.child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("…"),
                );
            }
        }

        // Also show explored sideline moves if in Explore mode.
        if let Some(explore) = &self.openings.explore {
            if !explore.moves.is_empty() {
                let mut pos = explore.origin_board;
                let mut sideline = div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .pl_2()
                    .border_l_1()
                    .border_color(rgb(theme::CARD_BORDER));
                for mv in &explore.moves {
                    let san = game::san_for_move(&pos, *mv);
                    pos = pos.make_move_new(*mv);
                    sideline = sideline.child(
                        div()
                            .px(px(4.0))
                            .py(px(1.0))
                            .rounded_sm()
                            .bg(rgb(0xdde8f5))
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(0x285680))
                            .child(san),
                    );
                }
                strip = strip.child(sideline);
            }
        }

        let nav_btn = |id: &'static str, glyph: &'static str, primary: bool| {
            div()
                .id(id)
                .flex_shrink_0()
                .w(px(34.0))
                .h(px(34.0))
                .rounded_lg()
                .bg(rgb(if primary {
                    theme::ACCENT
                } else {
                    theme::ROW_ALT
                }))
                .border_1()
                .border_color(rgb(if primary {
                    theme::ACCENT
                } else {
                    theme::CARD_BORDER
                }))
                .hover(|s| {
                    s.bg(rgb(if primary {
                        theme::ACCENT_HOVER
                    } else {
                        theme::SURFACE_HOVER
                    }))
                })
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(if primary {
                    theme::ACCENT_TEXT
                } else {
                    theme::TEXT_PRIMARY
                }))
                .cursor_pointer()
                .child(glyph)
        };

        div()
            .w_full()
            .px_5()
            .py_4()
            .rounded_2xl()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child("Line"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(format!("({total_plies} moves)")),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(strip)
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                nav_btn("ot-line-restart", "‹", false)
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.restart_opening_line(cx);
                                    })),
                            )
                            .child(
                                nav_btn("ot-line-action", "▸", true)
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.bottom_line_primary_action(cx);
                                    })),
                            )
                            .child(
                                nav_btn("ot-line-next", "›", false)
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.next_opening_line(cx);
                                    })),
                            ),
                    ),
            )
    }
}

fn side_dot_clone(player_color: Color) -> impl IntoElement {
    div()
        .w(px(10.0))
        .h(px(10.0))
        .rounded_full()
        .bg(rgb(if player_color == Color::White {
            theme::CARD_BG
        } else {
            theme::TEXT_PRIMARY
        }))
        .border_1()
        .border_color(rgb(theme::TEXT_PRIMARY))
}

fn eval_cp_for_side(analysis: &engine::Analysis, side: Color) -> i32 {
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

fn color_label(color: Color) -> &'static str {
    match color {
        Color::White => "White",
        Color::Black => "Black",
    }
}

fn square_top_left(sq: Square, sq_size: f32, flipped: bool) -> (f32, f32) {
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

fn progress_ring(fraction: f32) -> impl IntoElement {
    progress_ring_sized(fraction, 50.0)
}

fn progress_ring_sized(fraction: f32, size: f32) -> impl IntoElement {
    let frac = fraction.clamp(0.0, 1.0);
    let pct_label = format!("{}%", (frac * 100.0).round() as u32);
    let stroke_w = if size >= 62.0 { 5.5 } else { 4.5 };
    div()
        .relative()
        .flex_shrink_0()
        .w(px(size))
        .h(px(size))
        .flex()
        .items_center()
        .justify_center()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let cx = bounds.origin.x.as_f32() + bounds.size.width.as_f32() / 2.0;
                    let cy = bounds.origin.y.as_f32() + bounds.size.height.as_f32() / 2.0;
                    let r = (bounds.size.width.as_f32().min(bounds.size.height.as_f32()) / 2.0)
                        - stroke_w;
                    let segments = 32;
                    let track_pts: Vec<_> = (0..segments)
                        .map(|i| {
                            let a = std::f32::consts::TAU * i as f32 / segments as f32;
                            point(px(cx + a.cos() * r), px(cy + a.sin() * r))
                        })
                        .collect();
                    let mut track = PathBuilder::stroke(px(stroke_w));
                    track.add_polygon(&track_pts, true);
                    if let Ok(path) = track.build() {
                        window.paint_path(path, rgba(theme::SAGE_SOFT << 8 | 0xff));
                    }
                    if frac > 0.005 {
                        let arc_steps = ((segments as f32 * frac).ceil() as usize).max(2);
                        let mut arc = PathBuilder::stroke(px(stroke_w));
                        for i in 0..=arc_steps {
                            let t = (i as f32 / arc_steps as f32) * frac;
                            let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * t;
                            let p = point(px(cx + a.cos() * r), px(cy + a.sin() * r));
                            if i == 0 {
                                arc.move_to(p);
                            } else {
                                arc.line_to(p);
                            }
                        }
                        if let Ok(path) = arc.build() {
                            window.paint_path(path, rgba(theme::ACCENT << 8 | 0xff));
                        }
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .child(
            div()
                .text_xs()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(theme::TEXT_PRIMARY))
                .child(pct_label),
        )
}

fn menu_item<F>(
    label: &'static str,
    id: &'static str,
    cx: &mut Context<ReviewApp>,
    action: F,
) -> impl IntoElement
where
    F: Fn(&mut ReviewApp, &mut Context<ReviewApp>) + 'static,
{
    div()
        .id(id)
        .px_3()
        .py_2()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme::TEXT_PRIMARY))
        .hover(|s| s.bg(rgb(theme::SAGE_SOFT)))
        .cursor_pointer()
        .on_click(cx.listener(move |app, _, _, cx| {
            cx.stop_propagation();
            action(app, cx);
        }))
        .child(label)
}
