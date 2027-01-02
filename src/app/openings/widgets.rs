use super::CompletionOverlay;
use crate::{
    app::{ReviewApp, panels, theme},
    engine,
    opening_trainer::CLEAN_RUNS_TO_COMPLETE,
};
use chess::Color;
use gpui::{
    Animation, AnimationExt, Context, InteractiveElement, IntoElement, ParentElement,
    PathBuilder, StatefulInteractiveElement, Styled, canvas, div, ease_in_out, point, px, rgb,
    rgba,
};
use std::time::Duration;

impl ReviewApp {
    pub(super) fn lesson_eval_bar(&self, board_size: f32, flipped: bool) -> impl IntoElement {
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
            .map(panels::real_eval_label)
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

    pub(super) fn completion_overlay_element(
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

}

pub(super) fn side_dot_clone(player_color: Color) -> impl IntoElement {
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


pub(super) fn progress_ring(fraction: f32) -> impl IntoElement {
    progress_ring_sized(fraction, 50.0)
}

pub(super) fn progress_ring_sized(fraction: f32, size: f32) -> impl IntoElement {
    progress_ring_styled(
        fraction,
        size,
        theme::SAGE_SOFT << 8 | 0xff,
        theme::ACCENT << 8 | 0xff,
        theme::TEXT_PRIMARY,
    )
}

pub(super) fn progress_ring_on_dark(fraction: f32, size: f32) -> impl IntoElement {
    progress_ring_styled(
        fraction,
        size,
        0x2e5846ff,
        0x7cb074ff,
        theme::SIDEBAR_TEXT,
    )
}

fn progress_ring_styled(
    fraction: f32,
    size: f32,
    track_rgba: u32,
    arc_rgba: u32,
    label_rgb: u32,
) -> impl IntoElement {
    let frac = fraction.clamp(0.0, 1.0);
    let pct_label = format!("{}%", (frac * 100.0).round() as u32);
    let stroke_w = if size >= 76.0 {
        7.5
    } else if size >= 62.0 {
        5.5
    } else {
        4.5
    };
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
                    let segments = 40;
                    let track_pts: Vec<_> = (0..segments)
                        .map(|i| {
                            let a = std::f32::consts::TAU * i as f32 / segments as f32;
                            point(px(cx + a.cos() * r), px(cy + a.sin() * r))
                        })
                        .collect();
                    let mut track = PathBuilder::stroke(px(stroke_w));
                    track.add_polygon(&track_pts, true);
                    if let Ok(path) = track.build() {
                        window.paint_path(path, rgba(track_rgba));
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
                            window.paint_path(path, rgba(arc_rgba));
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
                .text_size(px(if size >= 76.0 { 16.0 } else { 12.0 }))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(label_rgb))
                .child(pct_label),
        )
}

pub(super) fn menu_item<F>(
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
