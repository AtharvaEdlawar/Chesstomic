use crate::engine::{Analysis, TerminalResult};
use chess::{Board, ChessMove, Color};

const WINNING_CHANCE_SCALE: f64 = 0.003_682_08;
pub const EXCELLENT_MAX_LOSS: f64 = 0.02;
pub const GOOD_MAX_LOSS: f64 = 0.05;
pub const INACCURACY_MAX_LOSS: f64 = 0.10;
pub const MISTAKE_MAX_LOSS: f64 = 0.20;
pub const MISS_PREVIOUS_MOVE_MIN_LOSS: f64 = 0.10;
pub const MISS_MIN_CHANCE_BEFORE: f64 = 0.70;
pub const MISS_MAX_CHANCE_AFTER: f64 = 0.60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveLabel {
    Book,
    Best,
    Excellent,
    Good,
    Inaccuracy,
    Mistake,
    Miss,
    Blunder,
}

impl MoveLabel {
    pub const ALL: [Self; 8] = [
        Self::Book,
        Self::Best,
        Self::Excellent,
        Self::Good,
        Self::Inaccuracy,
        Self::Mistake,
        Self::Miss,
        Self::Blunder,
    ];

    pub fn icon_name(self) -> &'static str {
        match self {
            Self::Book => "book",
            Self::Best => "best",
            Self::Excellent => "excellent",
            Self::Good => "good",
            Self::Inaccuracy => "inaccuracy",
            Self::Mistake => "mistake",
            Self::Miss => "miss",
            Self::Blunder => "blunder",
        }
    }

    pub fn replaces_with_miss(self) -> bool {
        matches!(self, Self::Inaccuracy | Self::Mistake | Self::Blunder)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveAssessment {
    pub label: MoveLabel,
    pub better_move: Option<String>,
}

pub fn assess_game(
    moves: &[ChessMove],
    positions: &[Board],
    analysis: &[Option<Analysis>],
) -> Vec<Option<MoveAssessment>> {
    (0..moves.len())
        .map(|index| {
            let mover = positions.get(index)?.side_to_move();
            let before = analysis.get(index)?.as_ref()?;
            let after = analysis.get(index + 1)?.as_ref()?;
            let previous_move_loss = index
                .checked_sub(1)
                .and_then(|previous| analysis.get(previous))
                .and_then(Option::as_ref)
                .and_then(|previous_before| move_loss(previous_before, before, !mover));
            classify_move(
                mover,
                &uci_move(&moves[index]),
                before,
                after,
                previous_move_loss,
            )
        })
        .collect()
}

pub fn classify_move(
    mover: Color,
    played_move: &str,
    before: &Analysis,
    after: &Analysis,
    previous_move_loss: Option<f64>,
) -> Option<MoveAssessment> {
    if before
        .candidates
        .first()
        .is_some_and(|candidate| candidate.best_move == played_move)
    {
        return Some(MoveAssessment {
            label: MoveLabel::Best,
            better_move: None,
        });
    }

    let (chance_before, chance_after) = move_chances(before, after, mover)?;
    let loss = (chance_before - chance_after).max(0.0);
    let mut label = label_for_loss(loss);
    if label.replaces_with_miss()
        && previous_move_loss.is_some_and(|loss| loss > MISS_PREVIOUS_MOVE_MIN_LOSS)
        && chance_before >= MISS_MIN_CHANCE_BEFORE
        && chance_after < MISS_MAX_CHANCE_AFTER
    {
        label = MoveLabel::Miss;
    }
    Some(MoveAssessment {
        label,
        better_move: label
            .replaces_with_miss()
            .then(|| better_move(before))
            .flatten(),
    })
}

pub fn winning_chance(analysis: &Analysis, mover: Color) -> Option<f64> {
    if let Some(terminal) = analysis.terminal {
        return Some(match terminal {
            TerminalResult::Draw => 0.5,
            TerminalResult::WhiteWins if mover == Color::White => 1.0,
            TerminalResult::BlackWins if mover == Color::Black => 1.0,
            TerminalResult::WhiteWins | TerminalResult::BlackWins => 0.0,
        });
    }
    if let Some(mate_in) = analysis.white_mate_in {
        let mover_wins = if mover == Color::White {
            mate_in > 0
        } else {
            mate_in < 0
        };
        return Some(if mover_wins { 1.0 } else { 0.0 });
    }
    let white_score = analysis.white_score_cp? as f64;
    let mover_score = if mover == Color::White {
        white_score
    } else {
        -white_score
    };
    Some(1.0 / (1.0 + (-WINNING_CHANCE_SCALE * mover_score).exp()))
}

fn move_chances(before: &Analysis, after: &Analysis, mover: Color) -> Option<(f64, f64)> {
    Some((
        winning_chance(before, mover)?,
        winning_chance(after, mover)?,
    ))
}

fn move_loss(before: &Analysis, after: &Analysis, mover: Color) -> Option<f64> {
    let (chance_before, chance_after) = move_chances(before, after, mover)?;
    Some((chance_before - chance_after).max(0.0))
}

fn label_for_loss(loss: f64) -> MoveLabel {
    if loss <= EXCELLENT_MAX_LOSS {
        MoveLabel::Excellent
    } else if loss <= GOOD_MAX_LOSS {
        MoveLabel::Good
    } else if loss <= INACCURACY_MAX_LOSS {
        MoveLabel::Inaccuracy
    } else if loss <= MISTAKE_MAX_LOSS {
        MoveLabel::Mistake
    } else {
        MoveLabel::Blunder
    }
}

fn better_move(before: &Analysis) -> Option<String> {
    before
        .candidates
        .first()
        .map(|candidate| candidate.best_move.clone())
}

fn uci_move(mv: &ChessMove) -> String {
    let mut text = format!("{}{}", mv.get_source(), mv.get_dest());
    if let Some(promotion) = mv.get_promotion() {
        text.push(match promotion {
            chess::Piece::Queen => 'q',
            chess::Piece::Rook => 'r',
            chess::Piece::Bishop => 'b',
            chess::Piece::Knight => 'n',
            chess::Piece::King | chess::Piece::Pawn => unreachable!(),
        });
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{
        EXCELLENT_MAX_LOSS, GOOD_MAX_LOSS, INACCURACY_MAX_LOSS, MISS_PREVIOUS_MOVE_MIN_LOSS,
        MISTAKE_MAX_LOSS, MoveLabel, classify_move, label_for_loss, winning_chance,
    };
    use crate::engine::{Analysis, Candidate, TerminalResult};
    use chess::{Board, ChessMove, Color, Square};

    fn analysis(cp: Option<i32>, mate: Option<i32>, best: &str) -> Analysis {
        Analysis {
            depth: 12,
            candidates: if best.is_empty() {
                Vec::new()
            } else {
                vec![Candidate {
                    rank: 1,
                    white_score_cp: cp,
                    white_mate_in: mate,
                    best_move: best.into(),
                    principal_variation: best.into(),
                }]
            },
            white_score_cp: cp,
            white_mate_in: mate,
            terminal: None,
        }
    }

    fn cp_for_chance(chance: f64) -> i32 {
        ((chance / (1.0 - chance)).ln() / 0.003_682_08).round() as i32
    }

    #[test]
    fn white_and_black_moves_use_the_movers_point_of_view() {
        let white_ahead = analysis(Some(300), None, "a2a4");
        let black_ahead = analysis(Some(-300), None, "a2a4");
        assert!(winning_chance(&white_ahead, Color::White).unwrap() > 0.74);
        assert!(winning_chance(&white_ahead, Color::Black).unwrap() < 0.26);
        assert!(winning_chance(&black_ahead, Color::Black).unwrap() > 0.74);
        assert!(winning_chance(&black_ahead, Color::White).unwrap() < 0.26);
    }

    #[test]
    fn mate_scores_are_zero_or_one_for_the_mover() {
        let white_mates = analysis(None, Some(3), "");
        let black_mates = analysis(None, Some(-2), "");
        assert_eq!(winning_chance(&white_mates, Color::White), Some(1.0));
        assert_eq!(winning_chance(&white_mates, Color::Black), Some(0.0));
        assert_eq!(winning_chance(&black_mates, Color::Black), Some(1.0));
        assert_eq!(winning_chance(&black_mates, Color::White), Some(0.0));
    }

    #[test]
    fn terminal_checkmate_uses_the_real_winner_and_stalemate_is_half() {
        let white_wins = Analysis {
            terminal: Some(TerminalResult::WhiteWins),
            ..analysis(None, None, "")
        };
        let draw = Analysis {
            terminal: Some(TerminalResult::Draw),
            ..analysis(None, None, "")
        };
        assert_eq!(winning_chance(&white_wins, Color::White), Some(1.0));
        assert_eq!(winning_chance(&white_wins, Color::Black), Some(0.0));
        assert_eq!(winning_chance(&draw, Color::White), Some(0.5));
        assert_eq!(winning_chance(&draw, Color::Black), Some(0.5));
    }

    #[test]
    fn miss_requires_previous_blunder_and_the_chance_window() {
        let before = analysis(Some(cp_for_chance(0.75)), None, "e2e4");
        let after = analysis(Some(cp_for_chance(0.50)), None, "");
        assert_eq!(
            classify_move(Color::White, "d2d4", &before, &after, Some(0.11))
                .unwrap()
                .label,
            MoveLabel::Miss
        );
        assert_eq!(
            classify_move(
                Color::White,
                "d2d4",
                &before,
                &after,
                Some(MISS_PREVIOUS_MOVE_MIN_LOSS)
            )
            .unwrap()
            .label,
            MoveLabel::Blunder
        );
        let below_threshold = analysis(Some(cp_for_chance(0.69)), None, "");
        assert_ne!(
            classify_move(Color::White, "d2d4", &before, &below_threshold, Some(0.11))
                .unwrap()
                .label,
            MoveLabel::Miss
        );
        let above_after_threshold = analysis(Some(cp_for_chance(0.61)), None, "");
        assert_ne!(
            classify_move(
                Color::White,
                "d2d4",
                &before,
                &above_after_threshold,
                Some(0.11)
            )
            .unwrap()
            .label,
            MoveLabel::Miss
        );
    }

    #[test]
    fn every_loss_boundary_uses_the_requested_inclusive_threshold() {
        assert_eq!(label_for_loss(0.0), MoveLabel::Excellent);
        assert_eq!(label_for_loss(EXCELLENT_MAX_LOSS), MoveLabel::Excellent);
        assert_eq!(
            label_for_loss(EXCELLENT_MAX_LOSS + 0.000_001),
            MoveLabel::Good
        );
        assert_eq!(label_for_loss(GOOD_MAX_LOSS), MoveLabel::Good);
        assert_eq!(
            label_for_loss(GOOD_MAX_LOSS + 0.000_001),
            MoveLabel::Inaccuracy
        );
        assert_eq!(label_for_loss(INACCURACY_MAX_LOSS), MoveLabel::Inaccuracy);
        assert_eq!(
            label_for_loss(INACCURACY_MAX_LOSS + 0.000_001),
            MoveLabel::Mistake
        );
        assert_eq!(label_for_loss(MISTAKE_MAX_LOSS), MoveLabel::Mistake);
        assert_eq!(
            label_for_loss(MISTAKE_MAX_LOSS + 0.000_001),
            MoveLabel::Blunder
        );
    }

    #[test]
    fn first_engine_choice_is_best_and_lower_labels_show_its_move() {
        let before = analysis(Some(250), None, "e2e4");
        let after = analysis(Some(240), None, "");
        assert_eq!(
            classify_move(Color::White, "e2e4", &before, &after, None)
                .unwrap()
                .label,
            MoveLabel::Best
        );
        let weak_after = analysis(Some(-100), None, "");
        let assessment = classify_move(Color::White, "d2d4", &before, &weak_after, None).unwrap();
        assert_eq!(assessment.label, MoveLabel::Blunder);
        assert_eq!(assessment.better_move.as_deref(), Some("e2e4"));
    }

    #[test]
    fn white_and_black_move_classification_compares_scores_from_the_mover() {
        let white_before = analysis(Some(250), None, "e2e4");
        let white_after = analysis(Some(240), None, "");
        let white = classify_move(Color::White, "d2d4", &white_before, &white_after, None).unwrap();
        assert_eq!(white.label, MoveLabel::Excellent);

        let black_before = analysis(Some(-250), None, "e7e5");
        let black_after = analysis(Some(-240), None, "");
        let black = classify_move(Color::Black, "d7d5", &black_before, &black_after, None).unwrap();
        assert_eq!(black.label, MoveLabel::Excellent);
    }

    #[test]
    fn move_is_unlabeled_until_both_positions_have_cached_analysis() {
        let mv = ChessMove::new(Square::E2, Square::E4, None);
        let positions = [Board::default(), Board::default().make_move_new(mv)];
        let before = analysis(Some(20), None, "e2e4");
        let assessments = super::assess_game(&[mv], &positions, &[Some(before), None]);
        assert!(assessments[0].is_none());
    }
}
