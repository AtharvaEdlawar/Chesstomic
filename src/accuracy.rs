use crate::engine::{Analysis, TerminalResult};
use chess::{Board, Color};

const CP_WIN_SCALE: f64 = 0.003_682_08;
const MOVE_ACCURACY_BASE: f64 = 103.1668;
const MOVE_ACCURACY_DECAY: f64 = 0.04354;
const MOVE_ACCURACY_OFFSET: f64 = 3.1669;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameAccuracy {
    pub white: f64,
    pub black: f64,
}

pub fn calculate_game_accuracy(
    positions: &[Board],
    analyses: &[Analysis],
    book_moves: &[bool],
) -> Option<GameAccuracy> {
    let move_count = positions.len().checked_sub(1)?;
    if analyses.len() != positions.len() {
        return None;
    }

    let mut white_accuracies = Vec::new();
    let mut black_accuracies = Vec::new();
    for ply in 0..move_count {
        let accuracy = if book_moves.get(ply).copied().unwrap_or(false) {
            100.0
        } else {
            let mover = positions[ply].side_to_move();
            let before = win_chance_for(analyses.get(ply)?, mover);
            let after = win_chance_for(analyses.get(ply + 1)?, mover);
            move_accuracy((before - after).max(0.0))
        };
        match positions[ply].side_to_move() {
            Color::White => white_accuracies.push(accuracy),
            Color::Black => black_accuracies.push(accuracy),
        }
    }

    Some(GameAccuracy {
        white: player_accuracy(&white_accuracies),
        black: player_accuracy(&black_accuracies),
    })
}

fn win_chance_for(analysis: &Analysis, side: Color) -> f64 {
    let white_chance = match analysis.terminal {
        Some(TerminalResult::WhiteWins) => 100.0,
        Some(TerminalResult::BlackWins) => 0.0,
        Some(TerminalResult::Draw) => 50.0,
        None => match analysis.white_mate_in {
            Some(mate) if mate > 0 => 100.0,
            Some(_) => 0.0,
            None => {
                let cp = analysis.white_score_cp.unwrap_or(0) as f64;
                100.0 / (1.0 + (-CP_WIN_SCALE * cp).exp())
            }
        },
    };
    match side {
        Color::White => white_chance,
        Color::Black => 100.0 - white_chance,
    }
}

fn move_accuracy(drop: f64) -> f64 {
    (MOVE_ACCURACY_BASE * (-MOVE_ACCURACY_DECAY * drop).exp() - MOVE_ACCURACY_OFFSET)
        .clamp(0.0, 100.0)
}

fn player_accuracy(moves: &[f64]) -> f64 {
    if moves.is_empty() {
        return 100.0;
    }
    let arithmetic = moves.iter().sum::<f64>() / moves.len() as f64;
    let harmonic = if moves.iter().any(|score| *score <= 0.0) {
        0.0
    } else {
        moves.len() as f64 / moves.iter().map(|score| 1.0 / score).sum::<f64>()
    };
    (arithmetic + harmonic) / 2.0
}

#[cfg(test)]
mod tests {
    use super::calculate_game_accuracy;
    use crate::engine::{Analysis, TerminalResult};
    use chess::{Board, MoveGen, Square};

    fn score(cp: i32) -> Analysis {
        Analysis {
            depth: 12,
            candidates: Vec::new(),
            white_score_cp: Some(cp),
            white_mate_in: None,
            terminal: None,
        }
    }

    fn mate(result: TerminalResult) -> Analysis {
        Analysis {
            depth: 0,
            candidates: Vec::new(),
            white_score_cp: None,
            white_mate_in: None,
            terminal: Some(result),
        }
    }

    fn mate_score(mate_in: i32) -> Analysis {
        Analysis {
            depth: 12,
            candidates: Vec::new(),
            white_score_cp: None,
            white_mate_in: Some(mate_in),
            terminal: None,
        }
    }

    #[test]
    fn short_game_returns_accuracy_for_both_players_and_books_are_perfect() {
        let start = Board::default();
        let white_move = MoveGen::new_legal(&start).next().unwrap();
        let after_white = start.make_move_new(white_move);
        let black_move = MoveGen::new_legal(&after_white).next().unwrap();
        let after_black = after_white.make_move_new(black_move);
        let analyses = vec![score(0), score(-1000), score(1000)];
        let result = calculate_game_accuracy(
            &[start, after_white, after_black],
            &analyses,
            &[true, false],
        )
        .unwrap();
        assert!((result.white - 100.0).abs() < 0.001);
        assert_eq!(result.black, 0.0);
    }

    #[test]
    fn long_game_accuracy_uses_each_sides_moves() {
        let mut board = Board::default();
        let mut positions = vec![board];
        for (from, to) in [
            (Square::G1, Square::F3),
            (Square::G8, Square::F6),
            (Square::F3, Square::G1),
            (Square::F6, Square::G8),
        ]
        .into_iter()
        .cycle()
        .take(80)
        {
            let mv = MoveGen::new_legal(&board)
                .find(|mv| mv.get_source() == from && mv.get_dest() == to)
                .unwrap();
            board = board.make_move_new(mv);
            positions.push(board);
        }
        let analyses = vec![score(0); positions.len()];
        let result = calculate_game_accuracy(&positions, &analyses, &[]).unwrap();
        assert!((result.white - 100.0).abs() < 0.001);
        assert!((result.black - 100.0).abs() < 0.001);
    }

    #[test]
    fn checkmate_is_a_real_hundred_or_zero_win_chance() {
        let after_white_mate = mate(TerminalResult::BlackWins);
        let start = Board::default();
        let after = start.make_move_new(MoveGen::new_legal(&start).next().unwrap());
        let before_white_move = score(500);
        let before_and_mate = [before_white_move, after_white_mate];
        let result = calculate_game_accuracy(&[start, after], &before_and_mate, &[]).unwrap();
        assert_eq!(result.white, 0.0);
        assert_eq!(result.black, 100.0);
    }

    #[test]
    fn mate_scores_map_to_white_win_chance_before_mover_conversion() {
        let start = Board::default();
        let after = start.make_move_new(MoveGen::new_legal(&start).next().unwrap());
        let result =
            calculate_game_accuracy(&[start, after], &[mate_score(4), mate_score(-4)], &[])
                .unwrap();
        assert_eq!(result.white, 0.0);
        assert_eq!(result.black, 100.0);
    }
}
