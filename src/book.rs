use crate::game::Game;
use chess::{Board, Color, MoveGen, Piece};
use std::{collections::HashMap, sync::OnceLock};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opening {
    pub eco: String,
    pub name: String,
}

impl Opening {
    pub fn display_name(&self) -> Option<String> {
        if self.eco.is_empty() && self.name.is_empty() {
            None
        } else if self.eco.is_empty() {
            Some(self.name.clone())
        } else if self.name.is_empty() {
            Some(self.eco.clone())
        } else {
            Some(format!("{} · {}", self.eco, self.name))
        }
    }
}

#[derive(Clone, Debug)]
pub struct BookReview {
    /// One entry per move. A move is marked when the resulting position is in the book.
    pub book_moves: Vec<bool>,
    /// Last matched opening entry that has an ECO code or opening name.
    pub latest_opening: Option<Opening>,
}

pub fn review_game(game: &Game) -> BookReview {
    review_positions(
        &game.positions,
        game.moves.len(),
        game.started_from_custom_fen,
    )
}

fn review_positions(positions: &[Board], move_count: usize, custom_start: bool) -> BookReview {
    let mut book_moves = vec![false; move_count];
    if custom_start {
        return BookReview {
            book_moves,
            latest_opening: None,
        };
    }

    let openings = opening_book();
    let mut latest_opening = None;
    for move_index in 0..move_count {
        let Some(position) = positions.get(move_index + 1) else {
            break;
        };
        let key = position_key(*position);
        let Some(opening) = openings.get(&key) else {
            // Book membership is a prefix: never resume after the first miss.
            break;
        };
        book_moves[move_index] = true;
        if opening.display_name().is_some() {
            latest_opening = Some(opening.clone());
        }
    }
    BookReview {
        book_moves,
        latest_opening,
    }
}

pub fn position_key(board: Board) -> String {
    let fen = board.to_string();
    let fields: Vec<_> = fen.split_whitespace().take(4).collect();
    if fields.len() < 4 {
        return String::new();
    }
    let en_passant = if fields[3] == "-" || !has_legal_en_passant(board) {
        "-".to_string()
    } else {
        let rank = if board.side_to_move() == Color::White {
            '6'
        } else {
            '3'
        };
        format!("{}{rank}", fields[3].chars().next().unwrap_or('-'))
    };
    format!("{} {} {} {}", fields[0], fields[1], fields[2], en_passant)
}

fn has_legal_en_passant(board: Board) -> bool {
    if board.en_passant().is_none() {
        return false;
    }
    MoveGen::new_legal(&board).any(|mv| {
        board.piece_on(mv.get_source()) == Some(Piece::Pawn)
            && mv.get_source().get_file() != mv.get_dest().get_file()
            && board.piece_on(mv.get_dest()).is_none()
    })
}

fn opening_book() -> &'static HashMap<String, Opening> {
    static BOOK: OnceLock<HashMap<String, Opening>> = OnceLock::new();
    BOOK.get_or_init(|| {
        include_str!("../assets/book.tsv")
            .lines()
            .filter_map(|line| {
                let mut fields = line.trim_end_matches('\r').split('\t');
                let position = normalize_key(fields.next()?)?;
                let eco = fields.next().unwrap_or("").trim().to_string();
                let name = fields.next().unwrap_or("").trim().to_string();
                Some((position, Opening { eco, name }))
            })
            .collect()
    })
}

fn normalize_key(fen: &str) -> Option<String> {
    let fields: Vec<_> = fen.split_whitespace().take(4).collect();
    (fields.len() == 4).then(|| fields.join(" "))
}

#[cfg(test)]
mod tests {
    use super::{opening_book, position_key, review_game, review_positions};
    use crate::game::Game;
    use chess::{Board, Color, MoveGen, Piece, Square};
    use std::str::FromStr;

    #[test]
    fn known_opening_line_is_marked_book() {
        let game = Game::parse_pgn("1. e4 e5 2. Nf3 Nc6 *").unwrap();
        let review = review_game(&game);
        assert!(review.book_moves.iter().all(|is_book| *is_book));
        assert!(
            review
                .latest_opening
                .as_ref()
                .unwrap()
                .name
                .contains("King's Knight")
        );
    }

    #[test]
    fn book_stops_at_first_miss_even_if_a_later_position_is_in_the_book() {
        let after_e4 = Board::default().make_move_new(
            MoveGen::new_legal(&Board::default())
                .find(|mv| mv.get_source() == Square::E2 && mv.get_dest() == Square::E4)
                .unwrap(),
        );
        let unknown = Board::from_str("8/8/8/8/8/8/8/K6k w - - 0 1").unwrap();
        let review = review_positions(&[Board::default(), after_e4, unknown, after_e4], 3, false);
        assert_eq!(review.book_moves, vec![true, false, false]);
    }

    #[test]
    fn transposed_move_orders_match_the_same_book_position() {
        let first = Game::parse_pgn("1. e4 e5 2. Nf3 Nc6 *").unwrap();
        let transposed = Game::parse_pgn("1. Nf3 Nc6 2. e4 e5 *").unwrap();
        let first_key = position_key(*first.positions.last().unwrap());
        let transposed_key = position_key(*transposed.positions.last().unwrap());
        assert_eq!(first_key, transposed_key);
        assert!(opening_book().contains_key(&first_key));
        assert!(
            review_game(&transposed)
                .book_moves
                .iter()
                .all(|is_book| *is_book)
        );
    }

    #[test]
    fn en_passant_key_is_kept_when_the_capture_is_legal() {
        let board =
            Board::from_str("rnbqkb1r/pp1p1ppp/5n2/2pPp3/2P5/8/PP2PPPP/RNBQKBNR w KQkq e6 0 1")
                .unwrap();
        assert!(MoveGen::new_legal(&board).any(|mv| {
            board.piece_on(mv.get_source()) == Some(Piece::Pawn)
                && mv.get_source().get_file() != mv.get_dest().get_file()
                && board.piece_on(mv.get_dest()).is_none()
        }));
        let key = position_key(board);
        assert!(key.ends_with(" e6"));
        assert!(opening_book().contains_key(&key));
    }

    #[test]
    fn custom_fen_games_never_receive_book_labels() {
        let game = Game::parse_pgn(
            "[SetUp \"1\"]\n[FEN \"rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1\"]\n\n1. e4 *",
        )
        .unwrap();
        let review = review_game(&game);
        assert!(review.book_moves.iter().all(|is_book| !is_book));
        assert!(review.latest_opening.is_none());
    }

    #[test]
    fn en_passant_field_is_cleared_when_no_legal_capture_exists() {
        let board = Board::from_str("k3r3/8/8/3pP3/8/8/8/4K3 w - d6 0 1").unwrap();
        assert_eq!(board.side_to_move(), Color::White);
        assert!(board.en_passant().is_some());
        assert!(!MoveGen::new_legal(&board).any(|mv| {
            board.piece_on(mv.get_source()) == Some(Piece::Pawn)
                && mv.get_source().get_file() != mv.get_dest().get_file()
                && board.piece_on(mv.get_dest()).is_none()
        }));
        assert!(position_key(board).ends_with(" -"));
    }
}
