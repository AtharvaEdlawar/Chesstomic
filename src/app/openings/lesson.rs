use super::{
    MOVE_ANIM_MS, TrainerScreen, color_label, square_top_left,
    widgets::{menu_item, side_dot_clone},
};
use crate::{
    app::{
        ReviewApp,
        arrows::{paint_arrow_oriented, parse_uci_move},
        blend_rgb,
        board::piece_token,
        theme,
    },
    game,
    opening_trainer::{CLEAN_RUNS_TO_COMPLETE, OpeningLine, TrainerMode},
};
use chess::{Color, File, Rank, Square};
use gpui::{
    Animation, AnimationExt, Context, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, SharedString, StatefulInteractiveElement, Styled, canvas, div,
    ease_in_out, px, relative, rgb, rgba,
};
use std::time::Duration;

impl ReviewApp {
    // -----------------------------------------------------------------------
    // Screen 2: Guided Lesson (+ Completion, Eval Bar, Explore, Mistake/Why?)
    // -----------------------------------------------------------------------
    pub(super) fn openings_lesson_view(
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
                    .child(menu_item("View Variations", "ot-menu-tree", cx, |app, cx| {
                        if let Some(line) = app.openings.current_line() {
                            let fam = line.family.clone();
                            let lid = line.id.clone();
                            app.open_opening_tree(&fam, TrainerScreen::Lesson, Some(lid), cx);
                        }
                    }))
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
                    .child({
                        let tree_family = line.family.clone();
                        let tree_line_id = line.id.clone();
                        div()
                            .id("ot-lesson-tree-btn")
                            .flex_shrink_0()
                            .px_3()
                            .py(px(6.0))
                            .rounded_lg()
                            .bg(rgb(theme::SAGE_SOFT))
                            .border_1()
                            .border_color(rgb(theme::SAGE_SELECTED_BORDER))
                            .hover(|s| s.bg(rgb(0xd4e7d2)))
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::ACCENT))
                            .cursor_pointer()
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.open_opening_tree(
                                    &tree_family,
                                    TrainerScreen::Lesson,
                                    Some(tree_line_id.clone()),
                                    cx,
                                );
                            }))
                            .child("View Variations")
                    })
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
