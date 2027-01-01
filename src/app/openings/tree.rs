use super::TrainerScreen;
use crate::{
    app::{ReviewApp, theme},
    opening_trainer::{OpeningLine, ProgressStore},
};
use chess::Color;
use gpui::{
    Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement, PathBuilder, ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement,
    Styled, canvas, div, point, px, rgb, rgba,
};
use std::collections::{BTreeMap, HashSet};

const NODE_W: f32 = 248.0;
const ROOT_W: f32 = 230.0;
const NODE_H: f32 = 40.0;
const COL_GAP: f32 = 48.0;
const ROW_STEP: f32 = 54.0;
const PAD_X: f32 = 32.0;
const PAD_Y: f32 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum NodeState {
    Unexplored,
    Unlocked,
    Mastered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EdgeBucket {
    Unexplored = 0,
    Unlocked = 1,
    Mastered = 2,
    Active = 3,
}

/// Precomputed node data stored once when opening the tree view so pan/zoom frames
/// do zero sorting, string formatting, or progress lookups.
#[derive(Clone, Debug)]
pub(super) struct CachedNode {
    pub display_label: SharedString,
    pub meta_text: SharedString,
    pub state: NodeState,
    pub on_active_path: bool,
    pub is_active_leaf: bool,
    pub x: f32,
    pub y: f32,
    pub width: f32,
}

/// Precomputed edge in world coordinates, bucketed for batched GPU path strokes.
#[derive(Clone, Copy, Debug)]
struct CachedEdge {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    bucket: EdgeBucket,
}

#[derive(Clone, Debug)]
pub(super) struct CachedVariationTree {
    pub family: String,
    pub nodes: Vec<CachedNode>,
    edges: Vec<CachedEdge>,
    pub summary_text: SharedString,
}

#[derive(Clone, Debug)]
struct VariationNode {
    label: String,
    eco: Option<String>,
    depth: usize,
    parent: Option<usize>,
    children: BTreeMap<String, usize>,
    child_order: Vec<usize>,
    all_lines: Vec<(&'static OpeningLine, NodeState)>,
    state: NodeState,
    mastered_count: usize,
    total_count: usize,
    on_active_path: bool,
    is_active_leaf: bool,
    x: f32,
    y: f32,
    width: f32,
}

fn line_node_state(line: &OpeningLine, color: Color, progress: &ProgressStore) -> NodeState {
    let p = progress.get(&line.id, color);
    if p.completed {
        NodeState::Mastered
    } else if p.total_runs > 0 || p.clean_streak > 0 || p.mistakes_total > 0 {
        NodeState::Unlocked
    } else {
        NodeState::Unexplored
    }
}

/// Splits a line's variation name into its hierarchical segments.
/// Example: `"Fianchetto Variation, Larsen Defense"` -> `["Fianchetto Variation", "Larsen Defense"]`.
fn variation_segments(line: &OpeningLine) -> Vec<String> {
    let trimmed = line.variation.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(line.family.trim()) {
        return Vec::new();
    }
    trimmed
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

pub(super) fn build_cached_tree(
    family: &str,
    lines: Vec<&'static OpeningLine>,
    color: Color,
    progress: &ProgressStore,
    active_line_id: Option<&str>,
) -> CachedVariationTree {
    let total_lines = lines.len();
    let mut mastered_lines = 0usize;
    let mut unlocked_lines = 0usize;
    let mut unexplored_lines = 0usize;

    let mut nodes = vec![VariationNode {
        label: family.to_string(),
        eco: None,
        depth: 0,
        parent: None,
        children: BTreeMap::new(),
        child_order: Vec::new(),
        all_lines: Vec::new(),
        state: NodeState::Unexplored,
        mastered_count: 0,
        total_count: 0,
        on_active_path: active_line_id.is_some(),
        is_active_leaf: false,
        x: 0.0,
        y: 0.0,
        width: ROOT_W,
    }];

    let mut active_node_set: HashSet<usize> = HashSet::new();
    let mut active_leaf_idx: Option<usize> = None;

    for line in lines {
        let st = line_node_state(line, color, progress);
        match st {
            NodeState::Mastered => mastered_lines += 1,
            NodeState::Unlocked => unlocked_lines += 1,
            NodeState::Unexplored => unexplored_lines += 1,
        }
        let is_active = active_line_id == Some(line.id.as_str());
        let segments = variation_segments(line);
        let mut cursor = 0usize;
        nodes[cursor].all_lines.push((line, st));
        if is_active {
            active_node_set.insert(0);
        }

        for (seg_idx, seg) in segments.iter().enumerate() {
            let depth = seg_idx + 1;
            let key = seg.to_ascii_lowercase();
            let next_idx = if let Some(&existing) = nodes[cursor].children.get(&key) {
                existing
            } else {
                let idx = nodes.len();
                nodes.push(VariationNode {
                    label: seg.clone(),
                    eco: Some(line.eco.clone()),
                    depth,
                    parent: Some(cursor),
                    children: BTreeMap::new(),
                    child_order: Vec::new(),
                    all_lines: Vec::new(),
                    state: NodeState::Unexplored,
                    mastered_count: 0,
                    total_count: 0,
                    on_active_path: false,
                    is_active_leaf: false,
                    x: 0.0,
                    y: 0.0,
                    width: NODE_W,
                });
                nodes[cursor].children.insert(key, idx);
                nodes[cursor].child_order.push(idx);
                idx
            };
            nodes[next_idx].all_lines.push((line, st));
            if let Some(eco) = &mut nodes[next_idx].eco {
                if line.eco < *eco {
                    *eco = line.eco.clone();
                }
            }
            if is_active {
                active_node_set.insert(next_idx);
            }
            cursor = next_idx;
        }

        if is_active {
            active_leaf_idx = Some(cursor);
        }
    }

    for node in &mut nodes {
        node.total_count = node.all_lines.len();
        node.mastered_count = node
            .all_lines
            .iter()
            .filter(|(_, s)| *s == NodeState::Mastered)
            .count();
        let any_activity = node
            .all_lines
            .iter()
            .any(|(_, s)| *s != NodeState::Unexplored);
        node.state = if node.total_count > 0 && node.mastered_count == node.total_count {
            NodeState::Mastered
        } else if any_activity {
            NodeState::Unlocked
        } else {
            NodeState::Unexplored
        };
    }

    for &idx in &active_node_set {
        nodes[idx].on_active_path = true;
    }
    if let Some(leaf_idx) = active_leaf_idx {
        nodes[leaf_idx].is_active_leaf = true;
    }

    let mut next_row = 0usize;
    let mut row_slot = vec![0.0f32; nodes.len()];
    assign_rows(0, &nodes, &mut next_row, &mut row_slot);

    for (idx, node) in nodes.iter_mut().enumerate() {
        node.x = if node.depth == 0 {
            PAD_X
        } else {
            PAD_X + ROOT_W + COL_GAP + (node.depth - 1) as f32 * (NODE_W + COL_GAP)
        };
        node.y = PAD_Y + row_slot[idx] * ROW_STEP;
    }

    let edges: Vec<CachedEdge> = nodes
        .iter()
        .filter_map(|node| {
            let p_idx = node.parent?;
            let parent = &nodes[p_idx];
            let bucket = if node.on_active_path {
                EdgeBucket::Active
            } else {
                match node.state {
                    NodeState::Mastered => EdgeBucket::Mastered,
                    NodeState::Unlocked => EdgeBucket::Unlocked,
                    NodeState::Unexplored => EdgeBucket::Unexplored,
                }
            };
            Some(CachedEdge {
                x1: parent.x + parent.width,
                y1: parent.y + NODE_H * 0.5,
                x2: node.x,
                y2: node.y + NODE_H * 0.5,
                bucket,
            })
        })
        .collect();

    let cached_nodes: Vec<CachedNode> = nodes
        .into_iter()
        .enumerate()
        .map(|(idx, node)| {
            let prefix = match node.state {
                NodeState::Mastered => "✓ ",
                NodeState::Unlocked if idx > 0 => "• ",
                _ => "",
            };
            let display_label = SharedString::from(format!("{prefix}{}", node.label));
            let meta_text = if node.is_active_leaf {
                SharedString::from("Current")
            } else if node.total_count > 1 || !node.child_order.is_empty() {
                SharedString::from(format!("{}/{}", node.mastered_count, node.total_count))
            } else if let Some(eco) = node.eco {
                SharedString::from(eco)
            } else {
                SharedString::from("")
            };
            CachedNode {
                display_label,
                meta_text,
                state: node.state,
                on_active_path: node.on_active_path,
                is_active_leaf: node.is_active_leaf,
                x: node.x,
                y: node.y,
                width: node.width,
            }
        })
        .collect();

    let summary_text = SharedString::from(format!(
        "{mastered_lines} / {total_lines} mastered · {unlocked_lines} unlocked · {unexplored_lines} unexplored"
    ));

    CachedVariationTree {
        family: family.to_string(),
        nodes: cached_nodes,
        edges,
        summary_text,
    }
}

fn assign_rows(
    idx: usize,
    nodes: &[VariationNode],
    next_row: &mut usize,
    row_slot: &mut [f32],
) -> f32 {
    let children = &nodes[idx].child_order;
    if children.is_empty() {
        let slot = *next_row as f32;
        *next_row += 1;
        row_slot[idx] = slot;
        return slot;
    }
    let mut first = 0.0;
    let mut last = 0.0;
    for (i, &child) in children.iter().enumerate() {
        let r = assign_rows(child, nodes, next_row, row_slot);
        if i == 0 {
            first = r;
        }
        last = r;
    }
    let mid = (first + last) * 0.5;
    row_slot[idx] = mid;
    mid
}

impl ReviewApp {
    pub(super) fn openings_tree_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(cached) = &self.openings.cached_tree else {
            return self.openings_home_view(cx).into_any_element();
        };

        let back_label = match self.openings.tree_return_to {
            TrainerScreen::Lesson => "← Back to lesson",
            _ => "← Back",
        };

        let legend_dot = |bg: u32, border: u32, label: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .w(px(11.0))
                        .h(px(11.0))
                        .rounded_full()
                        .bg(rgb(bg))
                        .border_1()
                        .border_color(rgb(border)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(label),
                )
        };

        let header = div()
            .flex_shrink_0()
            .w_full()
            .px_6()
            .py_3()
            .bg(rgb(theme::CARD_BG))
            .border_b_1()
            .border_color(rgb(theme::CARD_DIVIDER))
            .flex()
            .flex_wrap()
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
                            .id("ot-tree-back")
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
                                app.close_opening_tree(cx);
                            }))
                            .child(back_label),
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
                                    .child(format!("{} — Variations", cached.family)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .child(cached.summary_text.clone()),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_4()
                    .child(legend_dot(theme::ACCENT, theme::ACCENT, "Mastered"))
                    .child(legend_dot(
                        theme::SAGE_SOFT,
                        theme::SAGE_SELECTED_BORDER,
                        "Unlocked",
                    ))
                    .child(legend_dot(
                        0xfcf2d6,
                        theme::BOARD_HIGHLIGHT,
                        "Current variation",
                    ))
                    .child(legend_dot(0xe7e7e4, 0xc7c7c2, "Unexplored")),
            );

        let pan_x = self.openings.tree_pan_x;
        let pan_y = self.openings.tree_pan_y;
        let zoom = self.openings.tree_zoom;
        let is_dragging = self.openings.tree_dragging;

        // Read the last known viewport bounds for accurate off-screen node culling.
        let (_, _, vw, vh) = self
            .openings
            .tree_canvas_bounds
            .lock()
            .map(|b| *b)
            .unwrap_or((220.0, 108.0, 1600.0, 1000.0));

        // Clone only the cheap Vec<CachedEdge> (Copy structs) for the single batched paint pass.
        let edges_snapshot = cached.edges.clone();
        let bounds_cell = std::sync::Arc::clone(&self.openings.tree_canvas_bounds);

        // Single canvas pass: 1 batched path for the entire dot grid + at most 4 batched paths for edges.
        let edge_layer = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let ox = bounds.origin.x.as_f32();
                let oy = bounds.origin.y.as_f32();
                let bw = bounds.size.width.as_f32();
                let bh = bounds.size.height.as_f32();
                if let Ok(mut b) = bounds_cell.lock() {
                    *b = (ox, oy, bw, bh);
                }

                // Adapt dot spacing when zoomed out so dot count stays fast and crisp.
                let mut step = 28.0 * zoom;
                while step < 22.0 {
                    step *= 2.0;
                }
                while step > 56.0 {
                    step *= 0.5;
                }
                let start_x = pan_x.rem_euclid(step);
                let start_y = pan_y.rem_euclid(step);
                let r = (1.15 * zoom).clamp(0.8, 1.8);

                let mut dots_pb = PathBuilder::fill();
                let mut gx = start_x;
                while gx < bw {
                    let cx_d = ox + gx;
                    let mut gy = start_y;
                    while gy < bh {
                        let cy_d = oy + gy;
                        dots_pb.add_polygon(
                            &[
                                point(px(cx_d - r), px(cy_d - r)),
                                point(px(cx_d + r), px(cy_d - r)),
                                point(px(cx_d + r), px(cy_d + r)),
                                point(px(cx_d - r), px(cy_d + r)),
                            ],
                            true,
                        );
                        gy += step;
                    }
                    gx += step;
                }
                if let Ok(path) = dots_pb.build() {
                    window.paint_path(path, rgba(0xc7c2b3aa));
                }

                // Batch all visible Bezier connectors into 4 paths (one per visual bucket).
                let widths = [
                    (1.5 * zoom).max(0.9),
                    (2.2 * zoom).max(1.1),
                    (2.5 * zoom).max(1.2),
                    (3.2 * zoom).max(1.4),
                ];
                let colors = [
                    0xcfcfcaff,
                    theme::SAGE_SELECTED_BORDER << 8 | 0xff,
                    theme::ACCENT << 8 | 0xff,
                    theme::BOARD_HIGHLIGHT << 8 | 0xff,
                ];
                let mut builders = [
                    PathBuilder::stroke(px(widths[0])),
                    PathBuilder::stroke(px(widths[1])),
                    PathBuilder::stroke(px(widths[2])),
                    PathBuilder::stroke(px(widths[3])),
                ];
                let mut has_any = [false; 4];

                for edge in &edges_snapshot {
                    let x1 = pan_x + edge.x1 * zoom;
                    let y1 = pan_y + edge.y1 * zoom;
                    let x2 = pan_x + edge.x2 * zoom;
                    let y2 = pan_y + edge.y2 * zoom;
                    if x2 < -40.0 || x1 > bw + 40.0 {
                        continue;
                    }
                    if y1.max(y2) < -40.0 || y1.min(y2) > bh + 40.0 {
                        continue;
                    }
                    let b = edge.bucket as usize;
                    let mid_x = (x1 + x2) * 0.5;
                    builders[b].move_to(point(px(ox + x1), px(oy + y1)));
                    builders[b].cubic_bezier_to(
                        point(px(ox + x2), px(oy + y2)),
                        point(px(ox + mid_x), px(oy + y1)),
                        point(px(ox + mid_x), px(oy + y2)),
                    );
                    has_any[b] = true;
                }

                for (i, pb) in builders.into_iter().enumerate() {
                    if has_any[i] {
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, rgba(colors[i]));
                        }
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let mut tree_canvas = div()
            .id("ot-tree-canvas")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(theme::CANVAS_BG))
            .child(edge_layer);

        tree_canvas = if is_dragging {
            tree_canvas.cursor_grabbing()
        } else {
            tree_canvas.cursor_grab()
        };

        let sh = NODE_H * zoom;
        let font_px = (12.0 * zoom).clamp(8.5, 16.0);
        let pad_px = (12.0 * zoom).max(5.0);
        let radius_px = (12.0 * zoom).max(5.0);
        let gap_px = (6.0 * zoom).max(3.0);
        let badge_font_px = (10.5 * zoom).clamp(8.0, 13.5);
        let badge_pad_x = (6.0 * zoom).max(3.0);
        let badge_pad_y = (1.5 * zoom).max(1.0);
        let show_meta = zoom >= 0.55;

        for (idx, node) in cached.nodes.iter().enumerate() {
            let sx = pan_x + node.x * zoom;
            let sy = pan_y + node.y * zoom;
            let sw = node.width * zoom;
            // Exact viewport culling against real measured canvas bounds.
            if sx + sw < -40.0 || sx > vw + 40.0 || sy + sh < -40.0 || sy > vh + 40.0 {
                continue;
            }

            let (bg, border, fg, meta_fg) = if node.on_active_path {
                match node.state {
                    NodeState::Mastered => {
                        (theme::ACCENT, theme::BOARD_HIGHLIGHT, theme::ACCENT_TEXT, 0xd8ebd6)
                    }
                    NodeState::Unlocked => (
                        0xfcf4dd,
                        theme::BOARD_HIGHLIGHT,
                        theme::TEXT_PRIMARY,
                        theme::TEXT_SECONDARY,
                    ),
                    NodeState::Unexplored => (
                        0xfbf6e8,
                        theme::BOARD_HIGHLIGHT,
                        theme::TEXT_PRIMARY,
                        theme::TEXT_SECONDARY,
                    ),
                }
            } else {
                match node.state {
                    NodeState::Mastered => {
                        (theme::ACCENT, theme::ACCENT, theme::ACCENT_TEXT, 0xd8ebd6)
                    }
                    NodeState::Unlocked => (
                        theme::SAGE_SOFT,
                        theme::SAGE_SELECTED_BORDER,
                        theme::ACCENT,
                        theme::TEXT_SECONDARY,
                    ),
                    NodeState::Unexplored => (0xe7e7e4, 0xcfcfca, 0x6f726d, 0x90938e),
                }
            };

            let mut card = div()
                .id(SharedString::from(format!("ot-var-node-{idx}")))
                .absolute()
                .left(px(sx))
                .top(px(sy))
                .w(px(sw))
                .h(px(sh))
                .px(px(pad_px))
                .rounded(px(radius_px))
                .bg(rgb(bg))
                .border_color(rgb(border))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(gap_px))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(font_px))
                        .font_weight(if node.on_active_path || node.state != NodeState::Unexplored {
                            gpui::FontWeight::BOLD
                        } else {
                            gpui::FontWeight::MEDIUM
                        })
                        .text_color(rgb(fg))
                        .child(node.display_label.clone()),
                );

            if show_meta && !node.meta_text.is_empty() {
                let badge_bg = if node.is_active_leaf {
                    0xfcf2d6
                } else if node.state == NodeState::Mastered {
                    0x2e5b46
                } else {
                    bg
                };
                let badge_fg = if node.is_active_leaf {
                    theme::TEXT_PRIMARY
                } else {
                    meta_fg
                };
                card = card.child(
                    div()
                        .flex_shrink_0()
                        .px(px(badge_pad_x))
                        .py(px(badge_pad_y))
                        .rounded_full()
                        .bg(rgb(badge_bg))
                        .text_size(px(badge_font_px))
                        .font_weight(if node.is_active_leaf {
                            gpui::FontWeight::BOLD
                        } else {
                            gpui::FontWeight::MEDIUM
                        })
                        .text_color(rgb(badge_fg))
                        .child(node.meta_text.clone()),
                );
            }

            card = if node.on_active_path {
                card.border_2()
            } else {
                card.border_1()
            };
            tree_canvas = tree_canvas.child(card);
        }

        let hint_pill = div()
            .absolute()
            .bottom(px(14.0))
            .left(px(14.0))
            .px_3()
            .py(px(6.0))
            .rounded_full()
            .bg(rgba(theme::CARD_BG << 8 | 0xe6))
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
            .text_xs()
            .text_color(rgb(theme::TEXT_MUTED))
            .child("Drag to pan · Scroll to zoom");

        let viewport = div()
            .id("ot-tree-viewport")
            .relative()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, event: &MouseDownEvent, _, cx| {
                    app.begin_tree_pan(event.position, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|app, event: &MouseDownEvent, _, cx| {
                    app.begin_tree_pan(event.position, cx);
                }),
            )
            .on_mouse_move(cx.listener(|app, event: &MouseMoveEvent, _, cx| {
                app.update_tree_pan(event.position, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|app, _, _, cx| app.end_tree_pan(cx)),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|app, _, _, cx| app.end_tree_pan(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|app, _, _, cx| app.end_tree_pan(cx)),
            )
            .on_scroll(cx.listener(|app, event: &ScrollEvent, _, cx| {
                let (dx, dy) = match event.delta {
                    ScrollDelta::Pixels(pt) => (pt.x.as_f32(), pt.y.as_f32()),
                    ScrollDelta::Lines(pt) => (pt.x * 24.0, pt.y * 24.0),
                };
                if event.modifiers.control || event.modifiers.platform || dy.abs() >= dx.abs() {
                    let factor = if dy > 0.0 {
                        1.10
                    } else if dy < 0.0 {
                        1.0 / 1.10
                    } else {
                        1.0
                    };
                    if factor != 1.0 {
                        app.zoom_tree_at(event.position, factor, cx);
                    }
                } else {
                    app.openings.tree_pan_x += dx;
                    app.openings.tree_pan_y += dy;
                    cx.notify();
                }
            }))
            .child(tree_canvas)
            .child(hint_pill);

        div()
            .id("ot-tree-page")
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .h_full()
            .flex()
            .flex_col()
            .child(header)
            .child(viewport)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opening_trainer::OpeningTree;

    #[test]
    fn cached_variation_tree_groups_by_name_tracks_states_and_batches_edges() {
        let tree = OpeningTree::load_bundled();
        let lines: Vec<&'static OpeningLine> = tree
            .lines_in_family("King's Indian Defense")
            .into_iter()
            .filter(|l| l.variation.contains("Fianchetto Variation"))
            .take(4)
            .collect();
        assert!(lines.len() >= 2);

        let mut progress = ProgressStore::default();
        progress.record_practice_run(&lines[0].id, Color::Black, 0, false);
        progress.record_practice_run(&lines[0].id, Color::Black, 0, false);
        progress.record_practice_run(&lines[1].id, Color::Black, 1, false);

        let cached = build_cached_tree(
            "King's Indian Defense",
            lines.clone(),
            Color::Black,
            &progress,
            Some(&lines[1].id),
        );
        assert_eq!(cached.nodes[0].display_label.as_ref(), "King's Indian Defense");
        assert!(cached.summary_text.contains("1 / 4 mastered"));
        assert!(cached.summary_text.contains("1 unlocked"));
        assert!(cached.summary_text.contains("2 unexplored"));
        assert!(cached.nodes[0].on_active_path);
        assert!(cached.nodes.iter().any(|n| n.is_active_leaf));
        assert!(cached.edges.iter().any(|e| e.bucket == EdgeBucket::Active));
    }
}
