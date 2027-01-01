use super::{
    ReviewApp, arrows::paint_arrow_oriented, blend_rgb, board::piece_token, move_sound, theme,
};
use crate::{
    audio,
    opening_trainer::{
        CLEAN_RUNS_TO_COMPLETE, MoveCheckResult, OpeningLine, OpeningTree, ProgressStore,
        TrainerMode, TrainerSession,
    },
};
use chess::{Color, File, Rank, Square};
use gpui::{
    Context, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled, canvas, div,
    px, rgb, rgba,
};
use std::collections::HashSet;

const MAX_VISIBLE_FAMILIES: usize = 60;

pub(super) struct OpeningTrainerState {
    pub tree: &'static OpeningTree,
    pub progress: ProgressStore,
    pub session: TrainerSession,
    pub search_query: String,
    pub search_focused: bool,
    pub expanded_families: HashSet<String>,
    pub selected_square: Option<Square>,
    pub pending_opponent_reply: bool,
}

impl Default for OpeningTrainerState {
    fn default() -> Self {
        let tree = OpeningTree::load_bundled();
        let progress = ProgressStore::load_from_disk();
        let mut session = TrainerSession::default();
        let mut expanded_families = HashSet::new();
        if let Some((_, lines)) = tree.grouped_families("").into_iter().next() {
            if let Some(first) = lines.first() {
                expanded_families.insert(first.family.clone());
                session.start_line(first);
            }
        }
        Self {
            tree,
            progress,
            session,
            search_query: String::new(),
            search_focused: false,
            expanded_families,
            selected_square: None,
            pending_opponent_reply: false,
        }
    }
}

impl OpeningTrainerState {
    pub fn current_line(&self) -> Option<&'static OpeningLine> {
        let id = self.session.line_id.as_deref()?;
        self.tree.line_by_id(id)
    }
}

impl ReviewApp {
    pub(super) fn handle_openings_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.openings.search_focused {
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

    fn select_opening_line(&mut self, line_id: &str, cx: &mut Context<Self>) {
        let Some(line) = self.openings.tree.line_by_id(line_id) else {
            return;
        };
        let family = line.family.clone();
        self.openings.expanded_families.insert(family);
        self.openings.selected_square = None;
        self.openings.session.start_line(line);
        self.auto_play_opening_opponent(cx);
        cx.notify();
    }

    fn set_trainer_color(&mut self, color: Color, cx: &mut Context<Self>) {
        if self.openings.session.player_color == color {
            return;
        }
        self.openings.session.player_color = color;
        self.openings.selected_square = None;
        if let Some(line) = self.openings.current_line() {
            self.openings.session.start_line(line);
            self.auto_play_opening_opponent(cx);
        }
        cx.notify();
    }

    fn set_trainer_mode(&mut self, mode: TrainerMode, cx: &mut Context<Self>) {
        if self.openings.session.mode == mode {
            return;
        }
        self.openings.session.mode = mode;
        self.openings.selected_square = None;
        if let Some(line) = self.openings.current_line() {
            self.openings.session.start_line(line);
            self.auto_play_opening_opponent(cx);
        }
        cx.notify();
    }

    fn restart_opening_line(&mut self, cx: &mut Context<Self>) {
        self.openings.selected_square = None;
        if let Some(line) = self.openings.current_line() {
            self.openings.session.start_line(line);
            self.auto_play_opening_opponent(cx);
        }
        cx.notify();
    }

    fn next_opening_line(&mut self, cx: &mut Context<Self>) {
        let current_id = self.openings.session.line_id.as_deref().unwrap_or("");
        if let Some(next_id) = self
            .openings
            .tree
            .next_line_id(current_id, &self.openings.search_query)
        {
            self.select_opening_line(&next_id, cx);
        }
    }

    fn reveal_opening_hint(&mut self, cx: &mut Context<Self>) {
        if let Some(line) = self.openings.current_line() {
            self.openings.session.reveal_hint(line);
            cx.notify();
        }
    }

    fn auto_play_opening_opponent(&mut self, _cx: &mut Context<Self>) {
        let Some(line) = self.openings.current_line() else {
            return;
        };
        let ply_before = self.openings.session.current_ply;
        if let Some(opp_mv) = self.openings.session.advance_opponent_move(line) {
            if let (Some(&before), Some(&after)) = (
                line.positions.get(ply_before),
                line.positions.get(ply_before + 1),
            ) {
                audio::play(move_sound(before, opp_mv, after));
            }
            self.openings.pending_opponent_reply = false;
            if self
                .openings
                .session
                .maybe_record_completion(line, &mut self.openings.progress)
                .is_some()
            {
                self.openings.progress.save_to_disk();
            }
        }
    }

    fn begin_opening_drag(&mut self, square: Square, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.openings.search_focused = false;
        self.drag_source = None;
        self.drag_start_position = None;
        self.drag_position = None;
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

    fn attempt_opening_move(&mut self, source: Square, destination: Square, cx: &mut Context<Self>) {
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
                if let (Some(&before), Some(&after)) = (
                    line.positions.get(ply_before),
                    line.positions.get(ply_before + 1),
                ) {
                    audio::play(move_sound(before, mv, after));
                }
                if self
                    .openings
                    .session
                    .maybe_record_completion(line, &mut self.openings.progress)
                    .is_some()
                {
                    self.openings.progress.save_to_disk();
                } else {
                    self.auto_play_opening_opponent(cx);
                }
            }
            MoveCheckResult::Wrong { .. }
            | MoveCheckResult::NotYourTurn
            | MoveCheckResult::Finished => {
                self.openings.selected_square = None;
            }
        }
        cx.notify();
    }

    fn click_opening_square(&mut self, square: Square, cx: &mut Context<Self>) {
        self.openings.search_focused = false;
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
        board_size: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let clamped_board = board_size.clamp(280.0, 560.0);
        div()
            .id("opening-trainer-page")
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .h_full()
            .p_5()
            .flex()
            .gap_5()
            .on_click(cx.listener(|app, _, _, cx| {
                if app.openings.search_focused {
                    app.openings.search_focused = false;
                    cx.notify();
                }
            }))
            .child(self.openings_list_panel(cx))
            .child(self.openings_board_column(clamped_board, cx))
            .child(self.openings_controls_panel(cx))
    }

    fn openings_list_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.openings.search_query.clone();
        let searching = !query.trim().is_empty();
        let groups = self.openings.tree.grouped_families(&query);
        let total_groups = groups.len();
        let player_color = self.openings.session.player_color;
        let completed_total = self.openings.progress.completed_count_for(player_color);
        let selected_id = self.openings.session.line_id.as_deref();

        let search_border = if self.openings.search_focused {
            theme::ACCENT
        } else {
            theme::CARD_BORDER
        };
        let has_query = !query.is_empty();

        let mut search_box = div()
            .id("opening-search-input")
            .w_full()
            .px_3()
            .py(px(7.0))
            .rounded_lg()
            .bg(rgb(theme::ROW_ALT))
            .border_1()
            .border_color(rgb(search_border))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .cursor_text()
            .on_click(cx.listener(|app, _, _, cx| {
                app.openings.search_focused = true;
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_xs()
                    .text_color(rgb(if has_query {
                        theme::TEXT_PRIMARY
                    } else {
                        theme::TEXT_MUTED
                    }))
                    .child(if self.openings.search_focused {
                        format!("{query}|")
                    } else if has_query {
                        query.clone()
                    } else {
                        "Search opening or ECO…".into()
                    }),
            );
        if has_query {
            search_box = search_box.child(
                div()
                    .id("opening-search-clear")
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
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

        let mut list = div()
            .id("opening-groups-list")
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();

        for (family, lines) in groups.into_iter().take(MAX_VISIBLE_FAMILIES) {
            let expanded = searching || self.openings.expanded_families.contains(&family);
            let done_in_family = lines
                .iter()
                .filter(|l| self.openings.progress.is_completed(&l.id, player_color))
                .count();
            let toggle_family = family.clone();

            list = list.child(
                div()
                    .id(SharedString::from(format!("opening-family-{family}")))
                    .px_2()
                    .py(px(6.0))
                    .rounded_md()
                    .bg(rgb(theme::ROW_ALT))
                    .hover(|style| style.bg(rgb(theme::SURFACE_MUTED)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if !app.openings.expanded_families.remove(&toggle_family) {
                            app.openings.expanded_families.insert(toggle_family.clone());
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .truncate()
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(format!("{} {family}", if expanded { "▾" } else { "▸" })),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(rgb(if done_in_family == lines.len() && !lines.is_empty() {
                                theme::ACCENT
                            } else {
                                theme::TEXT_MUTED
                            }))
                            .child(format!("{done_in_family}/{}", lines.len())),
                    ),
            );

            if expanded {
                for line in lines {
                    let is_selected = selected_id == Some(line.id.as_str());
                    let progress = self.openings.progress.get(&line.id, player_color);
                    let select_id = line.id.clone();

                    let badge = if progress.completed {
                        div()
                            .flex_shrink_0()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded_full()
                            .bg(rgb(theme::SAGE_SOFT))
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::ACCENT))
                            .child("✓")
                            .into_any_element()
                    } else if progress.clean_streak > 0 {
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(format!("{}/{}", progress.clean_streak, CLEAN_RUNS_TO_COMPLETE))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    };

                    list = list.child(
                        div()
                            .id(SharedString::from(format!("opening-line-{}", line.id)))
                            .pl_4()
                            .pr_2()
                            .py(px(5.0))
                            .rounded_md()
                            .bg(rgb(if is_selected {
                                theme::SAGE_SOFT
                            } else {
                                theme::CARD_BG
                            }))
                            .hover(|style| style.bg(rgb(theme::SURFACE_MUTED)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.select_opening_line(&select_id, cx);
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_xs()
                                    .font_weight(if is_selected {
                                        gpui::FontWeight::SEMIBOLD
                                    } else {
                                        gpui::FontWeight::NORMAL
                                    })
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child(format!("{} · {}", line.eco, line.variation)),
                            )
                            .child(badge),
                    );
                }
            }
        }

        if total_groups == 0 {
            list = list.child(
                div()
                    .p_3()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("No openings match your search."),
            );
        } else if total_groups > MAX_VISIBLE_FAMILIES {
            list = list.child(
                div()
                    .px_2()
                    .py_2()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(format!(
                        "Showing {MAX_VISIBLE_FAMILIES} of {total_groups} openings — search to filter."
                    )),
            );
        }

        div()
            .flex_shrink_0()
            .w(px(280.0))
            .h_full()
            .min_h(px(0.0))
            .p_3()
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
                    .justify_between()
                    .child(
                        div()
                            .text_base()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child("Opening Trainer"),
                    )
                    .child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .rounded_full()
                            .bg(rgb(theme::SAGE_SOFT))
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::ACCENT))
                            .child(format!("{completed_total} done")),
                    ),
            )
            .child(search_box)
            .child(list)
    }

    fn openings_board_column(
        &self,
        board_size: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(line) = self.openings.current_line() else {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(rgb(theme::TEXT_MUTED))
                .child("Select an opening line to start training.")
                .into_any_element();
        };
        let flipped = self.openings.session.player_color == Color::Black;
        let board = self.openings.session.current_board(line);
        let piece_size = board_size / 8.0 * 0.93;
        let last_move = self
            .openings
            .session
            .current_ply
            .checked_sub(1)
            .and_then(|i| line.moves.get(i))
            .copied();
        let hint_move = self.openings.session.visible_hint_move(line);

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
                let square = Square::make_square(Rank::from_index(rank_idx), File::from_index(file_idx));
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
                let cell = match (board.piece_on(square), board.color_on(square)) {
                    _ if self.drag_source == Some(square) && self.drag_position.is_some() => {
                        div().into_any_element()
                    }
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
                        .hover(|style| style.opacity(0.86))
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

        if let Some(hint) = hint_move {
            let from = hint.get_source();
            let to = hint.get_dest();
            grid = grid.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        paint_arrow_oriented(
                            window,
                            bounds,
                            from,
                            to,
                            rgba(0x4ccf82dd),
                            flipped,
                        );
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        }

        div()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .w(px(board_size))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .truncate()
                                    .child(line.family.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .truncate()
                                    .child(format!("{} · {}", line.eco, line.variation)),
                            ),
                    ),
            )
            .child(grid)
            .into_any_element()
    }

    fn openings_controls_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(line) = self.openings.current_line() else {
            return div().w(px(250.0)).into_any_element();
        };
        let session = &self.openings.session;
        let progress = self.openings.progress.get(&line.id, session.player_color);
        let is_practice = session.mode == TrainerMode::Practice;
        let can_hint = is_practice && session.is_player_turn(line);

        let moves_text = line
            .san_moves
            .iter()
            .enumerate()
            .map(|(i, san)| {
                let prefix = if i % 2 == 0 {
                    format!("{}. ", i / 2 + 1)
                } else {
                    String::new()
                };
                if i < session.current_ply || session.mode == TrainerMode::Learn {
                    format!("{prefix}{san}")
                } else {
                    format!("{prefix}••")
                }
            })
            .collect::<Vec<_>>()
            .join(" ");

        let feedback_banner = if let Some(msg) = &session.last_feedback {
            let (bg, fg) = if session.last_feedback_is_error {
                (theme::ERROR_BG, theme::ERROR_TEXT)
            } else {
                (theme::NOTICE_BG, theme::NOTICE_TEXT)
            };
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(bg))
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(fg))
                .child(msg.clone())
                .into_any_element()
        } else {
            div().into_any_element()
        };

        let mut hint_btn = div()
            .id("opening-hint-btn")
            .flex_1()
            .px_3()
            .py_2()
            .rounded_md()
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
            .text_xs()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(if can_hint {
                theme::TEXT_PRIMARY
            } else {
                theme::TEXT_MUTED
            }))
            .child("Hint");
        if can_hint {
            hint_btn = hint_btn
                .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                .cursor_pointer()
                .on_click(cx.listener(|app, _, _, cx| app.reveal_opening_hint(cx)));
        }

        div()
            .flex_shrink_0()
            .w(px(250.0))
            .h_full()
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
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child("Play as"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(toggle_pill(
                                "White",
                                "op-color-white",
                                session.player_color == Color::White,
                                cx,
                                |app, cx| app.set_trainer_color(Color::White, cx),
                            ))
                            .child(toggle_pill(
                                "Black",
                                "op-color-black",
                                session.player_color == Color::Black,
                                cx,
                                |app, cx| app.set_trainer_color(Color::Black, cx),
                            )),
                    ),
            )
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
                            .child("Mode"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(toggle_pill(
                                "Learn",
                                "op-mode-learn",
                                session.mode == TrainerMode::Learn,
                                cx,
                                |app, cx| app.set_trainer_mode(TrainerMode::Learn, cx),
                            ))
                            .child(toggle_pill(
                                "Practice",
                                "op-mode-practice",
                                session.mode == TrainerMode::Practice,
                                cx,
                                |app, cx| app.set_trainer_mode(TrainerMode::Practice, cx),
                            )),
                    ),
            )
            .child(
                div()
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(theme::ROW_ALT))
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
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .child("Status"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(if progress.completed {
                                        theme::ACCENT
                                    } else {
                                        theme::TEXT_PRIMARY
                                    }))
                                    .child(if progress.completed {
                                        "Completed ✓".into()
                                    } else {
                                        format!(
                                            "{}/{} clean runs",
                                            progress.clean_streak, CLEAN_RUNS_TO_COMPLETE
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Mistakes this run")
                            .child(session.mistakes.to_string()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Progress")
                            .child(format!("{}/{} moves", session.current_ply, line.moves.len())),
                    ),
            )
            .child(feedback_banner)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(hint_btn)
                    .child(
                        div()
                            .id("opening-restart-btn")
                            .flex_1()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(theme::SURFACE_MUTED))
                            .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| app.restart_opening_line(cx)))
                            .child("Restart"),
                    ),
            )
            .child(self.action_button("Next line", "opening-next-btn", cx, |app, cx| {
                app.next_opening_line(cx)
            }))
            .child(
                div()
                    .id("opening-moves-strip")
                    .flex_1()
                    .min_h(px(0.0))
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(theme::ROW_ALT))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child("Line moves"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(moves_text),
                    ),
            )
            .into_any_element()
    }
}

fn toggle_pill<F>(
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
        .flex_1()
        .px_2()
        .py(px(6.0))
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
        .flex()
        .items_center()
        .justify_center()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(if active {
            theme::ACCENT_TEXT
        } else {
            theme::TEXT_PRIMARY
        }))
        .cursor_pointer()
        .on_click(cx.listener(move |app, _, _, cx| action(app, cx)))
        .child(label)
}
