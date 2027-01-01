use super::{
    ReviewApp, arrows::paint_arrow_oriented, blend_rgb, board::piece_token, move_sound, theme,
};
use crate::{
    audio,
    opening_trainer::{
        CLEAN_RUNS_TO_COMPLETE, MoveCheckResult, OpeningLine, OpeningTree, POPULAR_OPENINGS,
        ProgressStore, TrainerMode, TrainerSession,
    },
};
use chess::{ChessMove, Color, File, Piece, Rank, Square};
use gpui::{
    Animation, AnimationExt, Context, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, PathBuilder, Pixels, Point, SharedString,
    StatefulInteractiveElement, Styled, canvas, div, ease_in_out, point, px, relative, rgb, rgba,
};
use std::time::Duration;

const MOVE_ANIM_MS: u64 = 180;
const OPPONENT_DELAY_MS: u64 = 380;
const LEARN_TO_PRACTICE_DELAY_MS: u64 = 850;
const FINISH_ADVANCE_DELAY_MS: u64 = 1150;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrainerScreen {
    Home,
    Lesson,
}

#[derive(Clone, Debug)]
struct SlideAnimation {
    id: u64,
    mv: ChessMove,
    piece: Piece,
    side: Color,
}

pub(super) struct OpeningTrainerState {
    pub tree: &'static OpeningTree,
    pub progress: ProgressStore,
    pub session: TrainerSession,
    screen: TrainerScreen,
    active_family: Option<String>,
    pub search_query: String,
    pub search_focused: bool,
    menu_open: bool,
    pub selected_square: Option<Square>,
    waiting_for_timer: bool,
    timer_epoch: u64,
    slide_anim: Option<SlideAnimation>,
    next_anim_id: u64,
    status_override: Option<(String, bool)>, // (short instruction, is_error)
    opening_all_done: bool,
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
            menu_open: false,
            selected_square: None,
            waiting_for_timer: false,
            timer_epoch: 0,
            slide_anim: None,
            next_anim_id: 1,
            status_override: None,
            opening_all_done: false,
        }
    }
}

impl OpeningTrainerState {
    pub fn current_line(&self) -> Option<&'static OpeningLine> {
        let id = self.session.line_id.as_deref()?;
        self.tree.line_by_id(id)
    }

    fn bump_epoch(&mut self) -> u64 {
        self.timer_epoch = self.timer_epoch.wrapping_add(1);
        self.waiting_for_timer = false;
        self.timer_epoch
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

    /// Opens the guided Lesson screen for `family`, starting on the next uncompleted line
    /// with the natural side (Black for defences, White otherwise) or saved preference.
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
        self.openings.screen = TrainerScreen::Home;
        self.openings.menu_open = false;
        self.openings.slide_anim = None;
        self.openings.selected_square = None;
        self.openings.status_override = None;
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
        self.openings.selected_square = None;
        self.openings.slide_anim = None;
        self.openings.status_override = None;
        self.openings.opening_all_done = false;
        self.drag_source = None;
        self.drag_start_position = None;
        self.drag_position = None;
        self.openings.session.mode = mode;
        self.openings.session.start_line(line);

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
        if self.openings.waiting_for_timer || self.openings.session.mode != TrainerMode::Practice {
            return;
        }
        if let Some(line) = self.openings.current_line() {
            if self.openings.session.reveal_hint(line).is_some() {
                self.openings.status_override = Some(("Follow the arrow".into(), false));
                cx.notify();
            }
        }
    }

    fn trigger_slide_animation(&mut self, mv: ChessMove, before: chess::Board, cx: &mut Context<Self>) {
        let (Some(piece), Some(side)) = (before.piece_on(mv.get_source()), before.color_on(mv.get_source())) else {
            return;
        };
        let anim_id = self.openings.next_anim_id;
        self.openings.next_anim_id = self.openings.next_anim_id.wrapping_add(1);
        self.openings.slide_anim = Some(SlideAnimation {
            id: anim_id,
            mv,
            piece,
            side,
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(MOVE_ANIM_MS + 20))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.openings.slide_anim.as_ref().is_some_and(|a| a.id == anim_id) {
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
                if app.openings.timer_epoch != epoch || app.openings.screen != TrainerScreen::Lesson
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
                        app.trigger_slide_animation(opp_mv, before, cx);
                    }
                    if app.openings.session.is_finished(line) {
                        app.handle_line_finished(line, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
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
            let clean = self.openings.session.mistakes == 0 && !self.openings.session.used_hint;

            self.openings.status_override = Some((
                if completed_now && clean {
                    "Line completed!".into()
                } else if clean {
                    let streak = progress.as_ref().map_or(1, |p| p.clean_streak);
                    format!("Clean run ({streak}/{CLEAN_RUNS_TO_COMPLETE})")
                } else {
                    "Good! Try a clean run".into()
                },
                false,
            ));

            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(FINISH_ADVANCE_DELAY_MS))
                    .await;
                let _ = this.update(cx, |app, cx| {
                    if app.openings.timer_epoch != epoch
                        || app.openings.screen != TrainerScreen::Lesson
                    {
                        return;
                    }
                    if completed_now {
                        if let Some(ref fam) = family {
                            let all_lines = app.openings.tree.lines_in_family(fam);
                            let all_done = all_lines
                                .iter()
                                .all(|l| app.openings.progress.is_completed(&l.id, color));
                            if all_done {
                                app.openings.opening_all_done = true;
                                app.openings.waiting_for_timer = false;
                                app.openings.status_override =
                                    Some(("Opening complete!".into(), false));
                                cx.notify();
                                return;
                            }
                            if let Some(next_line) = app.openings.tree.next_line_in_family(
                                fam,
                                Some(&line.id),
                                color,
                                &app.openings.progress,
                            ) {
                                app.start_guided_line(next_line, TrainerMode::Learn, cx);
                                return;
                            }
                        }
                    }
                    app.start_guided_line(line, TrainerMode::Practice, cx);
                });
            })
            .detach();
        }
    }

    fn begin_opening_drag(
        &mut self,
        square: Square,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.openings.menu_open = false;
        self.drag_source = None;
        self.drag_start_position = None;
        self.drag_position = None;
        if self.openings.waiting_for_timer {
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
            self.drag_source = Some(square);
            self.drag_start_position = Some(position);
            self.openings.selected_square = Some(square);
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
        self.attempt_opening_move(source, destination, cx);
    }

    fn attempt_opening_move(
        &mut self,
        source: Square,
        destination: Square,
        cx: &mut Context<Self>,
    ) {
        if self.openings.waiting_for_timer {
            return;
        }
        let Some(line) = self.openings.current_line() else {
            return;
        };
        let ply_before = self.openings.session.current_ply;
        match self
            .openings
            .session
            .check_player_move(line, source, destination, None)
        {
            MoveCheckResult::Correct { mv } => {
                self.openings.selected_square = None;
                self.openings.status_override = None;
                if let (Some(&before), Some(&after)) = (
                    line.positions.get(ply_before),
                    line.positions.get(ply_before + 1),
                ) {
                    audio::play(move_sound(before, mv, after));
                    self.trigger_slide_animation(mv, before, cx);
                }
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
            }
            MoveCheckResult::NotYourTurn | MoveCheckResult::Finished => {
                self.openings.selected_square = None;
            }
        }
        cx.notify();
    }

    fn click_opening_square(&mut self, square: Square, cx: &mut Context<Self>) {
        self.openings.menu_open = false;
        if self.openings.waiting_for_timer {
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
                self.openings.selected_square = None;
                cx.notify();
                return;
            }
            if board.color_on(square) == Some(player_color) {
                self.openings.selected_square = Some(square);
                cx.notify();
                return;
            }
            self.attempt_opening_move(source, square, cx);
        } else if board.color_on(square) == Some(player_color) {
            self.openings.selected_square = Some(square);
            cx.notify();
        }
    }

    pub(super) fn openings_view(
        &self,
        viewport_board_size: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match self.openings.screen {
            TrainerScreen::Home => self.openings_home_view(cx).into_any_element(),
            TrainerScreen::Lesson => self
                .openings_lesson_view(viewport_board_size, cx)
                .into_any_element(),
        }
    }

    // -----------------------------------------------------------------------
    // Screen 1: Opening Trainer Home
    // -----------------------------------------------------------------------
    fn openings_home_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.openings.search_query.clone();
        let show_dropdown = self.openings.search_focused || !query.trim().is_empty();
        let search_results = if show_dropdown && !query.trim().is_empty() {
            self.openings.tree.search_families(&query, 8)
        } else {
            Vec::new()
        };

        let started = self.openings.progress.started_families(self.openings.tree);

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
            .py_3()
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
                    .w(px(32.0))
                    .h(px(32.0))
                    .rounded_full()
                    .bg(rgb(theme::SAGE_SOFT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(piece_token(Piece::Knight, Color::Black, 20.0)),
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
                        format!(
                            "{}|",
                            if has_query {
                                &query
                            } else {
                                ""
                            }
                        )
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
                    .py_1()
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

        let mut search_wrap = div()
            .relative()
            .w_full()
            .max_w(px(620.0))
            .flex()
            .flex_col()
            .child(search_bar);

        if show_dropdown && !query.trim().is_empty() {
            let mut dropdown = div()
                .w_full()
                .mt_1()
                .rounded_xl()
                .overflow_hidden()
                .bg(rgb(theme::CARD_BG))
                .border_1()
                .border_color(rgb(theme::CARD_BORDER))
                .shadow_lg()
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
                    let click_family = family.clone();
                    let mut row = div()
                        .id(SharedString::from(format!("ot-drop-{family}")))
                        .px_4()
                        .py_3()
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
                                .child(format!(
                                    "{} · {count} line{}",
                                    color_label(color),
                                    if count == 1 { "" } else { "s" }
                                )),
                        );
                    if i > 0 {
                        row = row.border_t_1().border_color(rgb(theme::CARD_DIVIDER));
                    }
                    dropdown = dropdown.child(row);
                }
            }
            search_wrap = search_wrap.child(dropdown);
        }

        // Either "Your progress" cards (most recent first) or 6 popular starter openings.
        let section = if !started.is_empty() {
            let mut grid = div().w_full().flex().flex_wrap().justify_center().gap_4();
            for summary in started {
                let family = summary.family.clone();
                let click_family = family.clone();
                let pct = if summary.total == 0 {
                    0.0
                } else {
                    summary.completed as f32 / summary.total as f32
                };
                grid = grid.child(
                    div()
                        .w(px(268.0))
                        .p_4()
                        .rounded_xl()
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
                                                .truncate()
                                                .text_sm()
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(rgb(theme::TEXT_PRIMARY))
                                                .child(family),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(theme::TEXT_SECONDARY))
                                                .child(format!(
                                                    "{} of {} lines",
                                                    summary.completed, summary.total
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(theme::TEXT_MUTED))
                                                .child(color_label(summary.preferred_color)),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("ot-cont-{click_family}")))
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
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.open_family_lesson(&click_family, cx);
                                }))
                                .child("Continue"),
                        ),
                );
            }
            div()
                .w_full()
                .max_w(px(860.0))
                .flex()
                .flex_col()
                .items_center()
                .gap_4()
                .child(
                    div()
                        .text_base()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child("Your progress"),
                )
                .child(grid)
        } else {
            let mut grid = div().w_full().flex().flex_wrap().justify_center().gap_4();
            for &name in &POPULAR_OPENINGS {
                let count = self.openings.tree.lines_in_family(name).len();
                let color = self.openings.progress.preferred_color(name);
                grid = grid.child(
                    div()
                        .id(SharedString::from(format!("ot-pop-{name}")))
                        .w(px(268.0))
                        .p_4()
                        .rounded_xl()
                        .bg(rgb(theme::CARD_BG))
                        .border_1()
                        .border_color(rgb(theme::CARD_BORDER))
                        .hover(|s| s.border_color(rgb(theme::SAGE_SELECTED_BORDER)))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.open_family_lesson(name, cx);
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
                                        .child(piece_token(Piece::Pawn, color, 20.0))
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(rgb(theme::TEXT_PRIMARY))
                                                .child(name),
                                        ),
                                )
                                .child(
                                    div()
                                        .px_2()
                                        .py(px(2.0))
                                        .rounded_full()
                                        .bg(rgb(theme::ROW_ALT))
                                        .text_xs()
                                        .text_color(rgb(theme::TEXT_SECONDARY))
                                        .child(color_label(color)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(theme::TEXT_MUTED))
                                        .child(format!("{count} lines")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::ACCENT))
                                        .child("Start →"),
                                ),
                        ),
                );
            }
            div()
                .w_full()
                .max_w(px(860.0))
                .flex()
                .flex_col()
                .items_center()
                .gap_4()
                .child(
                    div()
                        .text_base()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child("Popular openings"),
                )
                .child(grid)
        };

        div()
            .id("ot-home-page")
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .h_full()
            .overflow_y_scroll()
            .px_6()
            .py_8()
            .flex()
            .flex_col()
            .items_center()
            .gap_6()
            .on_click(cx.listener(|app, _, _, cx| {
                if app.openings.search_focused {
                    app.openings.search_focused = false;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_3xl()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child("Opening Trainer"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child("Guided lessons, then play from memory."),
                    ),
            )
            .child(search_wrap)
            .child(section)
    }

    // -----------------------------------------------------------------------
    // Screen 2: Guided Lesson
    // -----------------------------------------------------------------------
    fn openings_lesson_view(
        &self,
        viewport_board_size: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(line) = self.openings.current_line() else {
            return self.openings_home_view(cx).into_any_element();
        };
        let session = &self.openings.session;
        let flipped = session.player_color == Color::Black;
        let board_size = viewport_board_size.clamp(240.0, 680.0);
        let piece_size = board_size / 8.0 * 0.93;
        let board = session.current_board(line);
        let progress = self.openings.progress.get(&line.id, session.player_color);
        let family_lines = self.openings.tree.lines_in_family(&line.family);
        let family_done = family_lines
            .iter()
            .filter(|l| self.openings.progress.is_completed(&l.id, session.player_color))
            .count();
        let line_frac = if line.moves.is_empty() {
            1.0
        } else {
            session.current_ply as f32 / line.moves.len() as f32
        };

        let last_move = session
            .current_ply
            .checked_sub(1)
            .and_then(|i| line.moves.get(i))
            .copied();
        let hint_move = session.visible_hint_move(line);
        let anim_dest = self.openings.slide_anim.as_ref().map(|a| a.mv.get_dest());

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
                let is_selected = self.openings.selected_square == Some(square);
                let is_last =
                    last_move.is_some_and(|mv| mv.get_source() == square || mv.get_dest() == square);
                let square_color = if is_selected {
                    theme::BOARD_HIGHLIGHT
                } else if is_last {
                    blend_rgb(base_color, theme::BOARD_HIGHLIGHT, 0.42)
                } else {
                    base_color
                };
                let hide_for_drag =
                    self.drag_source == Some(square) && self.drag_position.is_some();
                let hide_for_anim = anim_dest == Some(square);
                let cell = match (board.piece_on(square), board.color_on(square)) {
                    _ if hide_for_drag || hide_for_anim => div().into_any_element(),
                    (Some(piece), Some(side)) => {
                        piece_token(piece, side, piece_size).into_any_element()
                    }
                    _ => div().into_any_element(),
                };
                rank_row = rank_row.child(
                    div()
                        .id(SharedString::from(format!("op-sq-{square}")))
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(square_color))
                        .cursor_pointer()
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
                        .child(cell),
                );
            }
            grid = grid.child(rank_row);
        }

        // Smooth 180ms sliding piece overlay.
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

        if let Some(hint) = hint_move {
            let from = hint.get_source();
            let to = hint.get_dest();
            grid = grid.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        paint_arrow_oriented(window, bounds, from, to, rgba(0x4ccf82dd), flipped);
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        }

        // Top lesson header with Back button, title, progress bar, and ⋯ menu.
        let mut menu_wrap = div().relative().child(
            div()
                .id("ot-lesson-menu-btn")
                .px_3()
                .py(px(5.0))
                .rounded_md()
                .bg(rgb(theme::SURFACE_MUTED))
                .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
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
            menu_wrap = menu_wrap.child(
                div()
                    .absolute()
                    .top(px(36.0))
                    .right_0()
                    .w(px(172.0))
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
                    .gap_3()
                    .min_w(px(0.0))
                    .child(
                        div()
                            .id("ot-back-btn")
                            .flex_shrink_0()
                            .px_3()
                            .py(px(5.0))
                            .rounded_md()
                            .bg(rgb(theme::SURFACE_MUTED))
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
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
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
                    .gap_3()
                    .child(
                        div()
                            .w(px(140.0))
                            .h(px(7.0))
                            .rounded_full()
                            .bg(rgb(theme::SURFACE_MUTED))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(line_frac.clamp(0.0, 1.0)))
                                    .rounded_full()
                                    .bg(rgb(theme::ACCENT)),
                            ),
                    )
                    .child(menu_wrap),
            );

        // One short instruction at a time.
        let (instruction, is_error) = if let Some((msg, err)) = &self.openings.status_override {
            (msg.clone(), *err)
        } else if self.openings.opening_all_done {
            ("Opening complete!".into(), false)
        } else if !session.is_player_turn(line) {
            ("Opponent's turn…".into(), false)
        } else if session.mode == TrainerMode::Learn {
            ("Play the highlighted move".into(), false)
        } else {
            ("Play from memory".into(), false)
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

        let mut hint_btn = div()
            .id("ot-hint-btn")
            .w_full()
            .py(px(10.0))
            .rounded_lg()
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
            .bg(rgb(if can_hint {
                theme::SURFACE_MUTED
            } else {
                theme::ROW_ALT
            }))
            .flex()
            .items_center()
            .justify_center()
            .text_sm()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(if can_hint {
                theme::TEXT_PRIMARY
            } else {
                theme::TEXT_MUTED
            }))
            .child("Hint");
        if can_hint {
            hint_btn = hint_btn
                .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                .cursor_pointer()
                .on_click(cx.listener(|app, _, _, cx| app.reveal_opening_hint(cx)));
        }

        let slim_panel = div()
            .flex_shrink_0()
            .w(px(248.0))
            .p_5()
            .rounded_xl()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
            .flex()
            .flex_col()
            .gap_4()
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
                            .bg(rgb(theme::SAGE_SOFT))
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::ACCENT))
                            .child(phase_label),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(format!("{family_done}/{}", family_lines.len())),
                    ),
            )
            .child(
                div()
                    .min_h(px(48.0))
                    .flex()
                    .items_center()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(if is_error {
                        theme::ERROR_TEXT
                    } else {
                        theme::TEXT_PRIMARY
                    }))
                    .child(instruction),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children((0..CLEAN_RUNS_TO_COMPLETE).map(|idx| {
                        let filled = progress.completed || idx < progress.clean_streak;
                        div()
                            .w(px(10.0))
                            .h(px(10.0))
                            .rounded_full()
                            .bg(rgb(if filled {
                                theme::ACCENT
                            } else {
                                theme::SURFACE_MUTED
                            }))
                    }))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("clean runs"),
                    ),
            )
            .child(hint_btn);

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
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .p_5()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_6()
                    .child(grid)
                    .child(slim_panel),
            )
            .into_any_element()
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
    let frac = fraction.clamp(0.0, 1.0);
    let pct_label = format!("{}%", (frac * 100.0).round() as u32);
    div()
        .relative()
        .flex_shrink_0()
        .w(px(50.0))
        .h(px(50.0))
        .flex()
        .items_center()
        .justify_center()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let cx = bounds.origin.x.as_f32() + bounds.size.width.as_f32() / 2.0;
                    let cy = bounds.origin.y.as_f32() + bounds.size.height.as_f32() / 2.0;
                    let r = (bounds.size.width.as_f32().min(bounds.size.height.as_f32()) / 2.0) - 4.0;
                    let segments = 32;
                    let track_pts: Vec<_> = (0..segments)
                        .map(|i| {
                            let a = std::f32::consts::TAU * i as f32 / segments as f32;
                            point(px(cx + a.cos() * r), px(cy + a.sin() * r))
                        })
                        .collect();
                    let mut track = PathBuilder::stroke(px(4.5));
                    track.add_polygon(&track_pts, true);
                    if let Ok(path) = track.build() {
                        window.paint_path(path, rgba(theme::SAGE_SOFT << 8 | 0xff));
                    }
                    if frac > 0.005 {
                        let arc_steps = ((segments as f32 * frac).ceil() as usize).max(2);
                        let mut arc = PathBuilder::stroke(px(4.5));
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
