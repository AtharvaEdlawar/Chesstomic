use crate::{
    app::{ReviewApp, arrows::parse_uci_move, move_sound, theme},
    audio, game,
    opening_trainer::{TrainerMode, uci_move},
};
use chess::{Board, ChessMove, MoveGen, Piece, Square};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, rgb,
};

#[derive(Clone, Debug)]
pub(super) struct ExploreState {
    pub(super) origin_moves: Vec<ChessMove>,
    pub(super) origin_board: Board,
    pub(super) moves: Vec<ChessMove>,
    pub(super) positions: Vec<Board>,
    pub(super) selected_square: Option<Square>,
}

impl ExploreState {
    pub(super) fn current_board(&self) -> Board {
        *self.positions.last().unwrap_or(&self.origin_board)
    }

    pub(super) fn last_move(&self) -> Option<ChessMove> {
        self.moves.last().copied()
    }

    pub(super) fn full_path_uci(&self) -> String {
        self.origin_moves
            .iter()
            .chain(self.moves.iter())
            .map(uci_move)
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(super) fn all_uci_moves(&self) -> Vec<String> {
        self.origin_moves
            .iter()
            .chain(self.moves.iter())
            .map(uci_move)
            .collect()
    }
}


impl ReviewApp {
    // -----------------------------------------------------------------------
    // 3. Explore Sidelines
    // -----------------------------------------------------------------------
    pub(super) fn enter_explore_mode(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn exit_explore_mode(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn play_explore_move(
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
    pub(super) fn explore_book_continuations(&self) -> Vec<(ChessMove, String, String)> {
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


    pub(super) fn explore_side_panel(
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

}
