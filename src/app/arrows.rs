use super::ReviewApp;
use chess::Square;
use gpui::{
    Bounds, Context, IntoElement, PathBuilder, Pixels, Styled, Window, canvas, div, point, px, rgba,
};

impl ReviewApp {
    pub(super) fn arrow_overlay(&self) -> impl IntoElement {
        let preview = match (self.arrow_start, self.arrow_hover) {
            (Some(from), Some(to)) if is_valid_arrow(from, to) => Some((from, to)),
            _ => None,
        };
        let best_move = self
            .shows_analysis()
            .then(|| {
                self.current_analysis()
                    .and_then(|analysis| analysis.candidates.first())
                    .and_then(|candidate| parse_uci_move(&candidate.best_move))
            })
            .flatten();
        if self.arrows.is_empty() && preview.is_none() && best_move.is_none() {
            return div().into_any_element();
        }
        let committed = self.arrows.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                for &(from, to) in &committed {
                    paint_arrow(window, bounds, from, to, rgba(0xf5a623cc));
                }
                if let Some((from, to)) = best_move {
                    paint_arrow(window, bounds, from, to, rgba(0x4ccf82dd));
                }
                if let Some((from, to)) = preview {
                    if !committed.contains(&(from, to)) {
                        paint_arrow(window, bounds, from, to, rgba(0xf5a62388));
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    pub(super) fn begin_arrow_drag(&mut self, square: Square, cx: &mut Context<Self>) {
        self.arrow_start = Some(square);
        self.arrow_hover = Some(square);
        cx.notify();
    }

    pub(super) fn update_arrow_hover(&mut self, square: Square, cx: &mut Context<Self>) {
        if self.arrow_start.is_none() || self.arrow_hover == Some(square) {
            return;
        }
        self.arrow_hover = Some(square);
        cx.notify();
    }

    pub(super) fn finish_arrow_drag(&mut self, destination: Square, cx: &mut Context<Self>) {
        let Some(source) = self.arrow_start.take() else {
            return;
        };
        self.arrow_hover = None;
        if is_valid_arrow(source, destination) {
            let arrow = (source, destination);
            if let Some(index) = self.arrows.iter().position(|&existing| existing == arrow) {
                self.arrows.remove(index);
            } else {
                self.arrows.push(arrow);
            }
        }
        cx.notify();
    }

    pub(super) fn clear_arrow_drag_if_active(&mut self, cx: &mut Context<Self>) {
        if self.arrow_start.take().is_some() {
            self.arrow_hover = None;
            cx.notify();
        }
    }
}

pub(super) fn parse_uci_move(value: &str) -> Option<(Square, Square)> {
    let bytes = value.as_bytes();
    if bytes.len() < 4 {
        return None;
    }
    let parse_square = |file: u8, rank: u8| {
        if !(b'a'..=b'h').contains(&file) || !(b'1'..=b'8').contains(&rank) {
            return None;
        }
        let bytes = [file, rank];
        let name = std::str::from_utf8(&bytes).ok()?;
        name.parse::<Square>().ok()
    };
    Some((
        parse_square(bytes[0], bytes[1])?,
        parse_square(bytes[2], bytes[3])?,
    ))
}

fn is_valid_arrow(from: Square, to: Square) -> bool {
    if from == to {
        return false;
    }
    let df = from
        .get_file()
        .to_index()
        .abs_diff(to.get_file().to_index());
    let dr = from
        .get_rank()
        .to_index()
        .abs_diff(to.get_rank().to_index());
    df == 0 || dr == 0 || df == dr || (df == 1 && dr == 2) || (df == 2 && dr == 1)
}

fn paint_arrow(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    from: Square,
    to: Square,
    color: gpui::Rgba,
) {
    paint_arrow_oriented(window, bounds, from, to, color, false);
}

pub(super) fn paint_arrow_oriented(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    from: Square,
    to: Square,
    color: gpui::Rgba,
    flipped: bool,
) {
    let square_size = bounds.size.width.as_f32().min(bounds.size.height.as_f32()) / 8.0;
    let origin_x = bounds.origin.x.as_f32();
    let origin_y = bounds.origin.y.as_f32();
    let center = |sq: Square| {
        let col = if flipped {
            (7 - sq.get_file().to_index()) as f32
        } else {
            sq.get_file().to_index() as f32
        };
        let row = if flipped {
            sq.get_rank().to_index() as f32
        } else {
            (7 - sq.get_rank().to_index()) as f32
        };
        (
            origin_x + (col + 0.5) * square_size,
            origin_y + (row + 0.5) * square_size,
        )
    };
    let (sx, sy) = center(from);
    let (ex, ey) = center(to);
    let dx = ex - sx;
    let dy = ey - sy;

    let half_shaft = square_size * 0.115;
    let half_head = square_size * 0.27;
    let head_len = square_size * 0.38;
    let start_offset = square_size * 0.24;
    let tip_pullback = square_size * 0.04;

    let df = from
        .get_file()
        .to_index()
        .abs_diff(to.get_file().to_index());
    let dr = from
        .get_rank()
        .to_index()
        .abs_diff(to.get_rank().to_index());
    let is_knight = (df == 1 && dr == 2) || (df == 2 && dr == 1);

    let pt = |x: f32, y: f32| point(px(x), px(y));
    let mut builder = PathBuilder::fill();

    if is_knight {
        let (u1x, u1y, u2x, u2y, bx, by) = if df == 2 {
            (dx.signum(), 0.0, 0.0, dy.signum(), ex, sy)
        } else {
            (0.0, dy.signum(), dx.signum(), 0.0, sx, ey)
        };
        let p0x = sx + u1x * start_offset;
        let p0y = sy + u1y * start_offset;
        let tip_x = ex - u2x * tip_pullback;
        let tip_y = ey - u2y * tip_pullback;
        let hbx = tip_x - u2x * head_len;
        let hby = tip_y - u2y * head_len;

        let vertices = [
            pt(p0x - u2x * half_shaft, p0y - u2y * half_shaft),
            pt(
                bx + u1x * half_shaft - u2x * half_shaft,
                by + u1y * half_shaft - u2y * half_shaft,
            ),
            pt(hbx + u1x * half_shaft, hby + u1y * half_shaft),
            pt(hbx + u1x * half_head, hby + u1y * half_head),
            pt(tip_x, tip_y),
            pt(hbx - u1x * half_head, hby - u1y * half_head),
            pt(hbx - u1x * half_shaft, hby - u1y * half_shaft),
            pt(
                bx - u1x * half_shaft + u2x * half_shaft,
                by - u1y * half_shaft + u2y * half_shaft,
            ),
            pt(p0x + u2x * half_shaft, p0y + u2y * half_shaft),
        ];
        builder.add_polygon(&vertices, true);
    } else {
        let len = (dx * dx + dy * dy).sqrt();
        if len < f32::EPSILON {
            return;
        }
        let ux = dx / len;
        let uy = dy / len;
        let px_n = -uy;
        let py_n = ux;

        let p0x = sx + ux * start_offset;
        let p0y = sy + uy * start_offset;
        let tip_x = ex - ux * tip_pullback;
        let tip_y = ey - uy * tip_pullback;
        let hbx = tip_x - ux * head_len;
        let hby = tip_y - uy * head_len;

        let vertices = [
            pt(p0x + px_n * half_shaft, p0y + py_n * half_shaft),
            pt(hbx + px_n * half_shaft, hby + py_n * half_shaft),
            pt(hbx + px_n * half_head, hby + py_n * half_head),
            pt(tip_x, tip_y),
            pt(hbx - px_n * half_head, hby - py_n * half_head),
            pt(hbx - px_n * half_shaft, hby - py_n * half_shaft),
            pt(p0x - px_n * half_shaft, p0y - py_n * half_shaft),
        ];
        builder.add_polygon(&vertices, true);
    }

    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

#[cfg(test)]
mod tests {
    use super::{is_valid_arrow, parse_uci_move};
    use chess::Square;

    #[test]
    fn valid_arrows_allow_straight_diagonal_and_knight_moves() {
        assert!(!is_valid_arrow(Square::E2, Square::E2));
        // Straight (rank and file)
        assert!(is_valid_arrow(Square::E2, Square::E4));
        assert!(is_valid_arrow(Square::A1, Square::H1));
        // Diagonal
        assert!(is_valid_arrow(Square::C1, Square::H6));
        assert!(is_valid_arrow(Square::D5, Square::B3));
        // Knight moves (both 2x1 and 1x2)
        assert!(is_valid_arrow(Square::G1, Square::F3));
        assert!(is_valid_arrow(Square::D4, Square::F5));
        assert!(is_valid_arrow(Square::D4, Square::B3));
        // Invalid shapes
        assert!(!is_valid_arrow(Square::A1, Square::B4));
        assert!(!is_valid_arrow(Square::D4, Square::F7));
    }

    #[test]
    fn parses_uci_best_moves_including_promotion_suffixes() {
        assert_eq!(parse_uci_move("e2e4"), Some((Square::E2, Square::E4)));
        assert_eq!(parse_uci_move("a7a8q"), Some((Square::A7, Square::A8)));
        assert_eq!(parse_uci_move("oops"), None);
    }
}
