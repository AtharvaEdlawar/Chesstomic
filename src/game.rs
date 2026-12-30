use chess::{Board, BoardStatus, ChessMove, Color, File, MoveGen, Piece, Rank, Square};
use std::str::FromStr;

#[derive(Clone)]
pub struct Game {
    pub positions: Vec<Board>,
    pub moves: Vec<ChessMove>,
    pub san_moves: Vec<String>,
    pub white: String,
    pub black: String,
    pub started_from_custom_fen: bool,
    pub has_result: bool,
    #[allow(dead_code)] // Parsed PGN termination metadata retained for result/sound handling.
    pub ended_by_resignation: bool,
}

impl Game {
    pub fn start_position() -> Self {
        Self {
            positions: vec![Board::default()],
            moves: Vec::new(),
            san_moves: Vec::new(),
            white: "White".into(),
            black: "Black".into(),
            started_from_custom_fen: false,
            has_result: false,
            ended_by_resignation: false,
        }
    }

    pub fn parse_pgn(source: &str) -> Result<Self, String> {
        let mut white = "White".to_string();
        let mut black = "Black".to_string();
        let mut fen = None;
        let mut result = None;
        let mut termination = None;
        let mut movetext = String::new();

        for line in source.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                if let Some((key, value)) = parse_tag(trimmed) {
                    match key.as_str() {
                        "White" => white = value,
                        "Black" => black = value,
                        "FEN" => fen = Some(value),
                        "Result" => result = Some(value),
                        "Termination" => termination = Some(value),
                        _ => {}
                    }
                }
            } else {
                movetext.push_str(line);
                movetext.push('\n');
            }
        }

        let started_from_custom_fen = fen.is_some();
        let start = match fen {
            Some(fen) => {
                Board::from_str(&fen).map_err(|error| format!("Invalid PGN FEN: {error}"))?
            }
            None => Board::default(),
        };
        let clean = strip_comments_and_variations(&movetext);
        let mut positions = vec![start];
        let mut moves = Vec::new();
        let mut san_moves = Vec::new();
        let mut board = start;

        for raw in clean.split_whitespace() {
            if raw.starts_with('$') {
                continue;
            }
            let token = strip_move_number(raw);
            if token.is_empty() {
                continue;
            }
            if is_result(token) {
                result = Some(token.to_string());
                continue;
            }
            if token == "e.p." || token == "ep" {
                continue;
            }
            let mv = parse_san(&board, token)
                .map_err(|message| format!("Move {} ({token}): {message}", moves.len() + 1))?;
            board = board.make_move_new(mv);
            moves.push(mv);
            san_moves.push(token.to_string());
            positions.push(board);
        }

        if moves.is_empty() {
            return Err("The PGN contains no main-line moves.".into());
        }
        let termination_says_resignation = termination
            .as_deref()
            .is_some_and(|value| value.to_ascii_lowercase().contains("resign"));
        let decisive_result = result
            .as_deref()
            .is_some_and(|value| matches!(value, "1-0" | "0-1"));
        let ended_by_resignation = termination_says_resignation
            || (decisive_result && board.status() != BoardStatus::Checkmate);
        let has_result = result
            .as_deref()
            .is_some_and(|value| matches!(value, "1-0" | "0-1" | "1/2-1/2"))
            || termination_says_resignation
            || board.status() != BoardStatus::Ongoing;
        Ok(Self {
            positions,
            moves,
            san_moves,
            white,
            black,
            started_from_custom_fen,
            has_result,
            ended_by_resignation,
        })
    }
}

fn parse_tag(line: &str) -> Option<(String, String)> {
    let body = line.strip_prefix('[')?.strip_suffix(']')?.trim();
    let (key, value) = body.split_once(char::is_whitespace)?;
    Some((key.to_string(), value.trim().trim_matches('"').to_string()))
}

fn strip_comments_and_variations(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut brace_depth = 0usize;
    let mut variation_depth = 0usize;
    let mut line_comment = false;
    for ch in text.chars() {
        if line_comment {
            if ch == '\n' {
                line_comment = false;
                output.push(' ');
            }
            continue;
        }
        if brace_depth > 0 {
            if ch == '{' {
                brace_depth += 1;
            }
            if ch == '}' {
                brace_depth -= 1;
            }
            continue;
        }
        if variation_depth > 0 {
            if ch == '(' {
                variation_depth += 1;
            }
            if ch == ')' {
                variation_depth -= 1;
            }
            continue;
        }
        match ch {
            '{' => brace_depth = 1,
            '(' => variation_depth = 1,
            ';' => line_comment = true,
            _ => output.push(ch),
        }
    }
    output
}

fn strip_move_number(token: &str) -> &str {
    let digit_end = token
        .char_indices()
        .find_map(|(index, ch)| (!ch.is_ascii_digit()).then_some(index))
        .unwrap_or(token.len());
    if digit_end > 0 {
        let rest = &token[digit_end..];
        let dot_count = rest.chars().take_while(|ch| *ch == '.').count();
        if dot_count > 0 {
            return rest[dot_count..].trim_end_matches(['!', '?']);
        }
    }
    token.trim_end_matches(['!', '?'])
}

fn is_result(token: &str) -> bool {
    matches!(token, "1-0" | "0-1" | "1/2-1/2" | "*")
}

fn parse_san(board: &Board, san: &str) -> Result<ChessMove, String> {
    let san = san.trim_end_matches(['+', '#', '!', '?']);
    let castle = san.replace('0', "O");
    let legal: Vec<ChessMove> = MoveGen::new_legal(board).collect();

    if castle == "O-O" || castle == "O-O-O" {
        let (source, destination) = match (board.side_to_move(), castle.as_str()) {
            (Color::White, "O-O") => (Square::E1, Square::G1),
            (Color::White, "O-O-O") => (Square::E1, Square::C1),
            (Color::Black, "O-O") => (Square::E8, Square::G8),
            (Color::Black, "O-O-O") => (Square::E8, Square::C8),
            _ => return Err("Invalid castling move.".into()),
        };
        return legal
            .into_iter()
            .find(|mv| mv.get_source() == source && mv.get_dest() == destination)
            .ok_or_else(|| "Castling is not legal in this position.".into());
    }

    let (base, promotion) = match san.split_once('=') {
        Some((base, suffix)) => (
            base,
            Some(parse_piece(suffix.chars().next().unwrap_or('Q'))?),
        ),
        None => (san, None),
    };
    if base.len() < 2 {
        return Err("Move token is too short.".into());
    }
    let destination_text = &base[base.len() - 2..];
    let destination = Square::from_str(destination_text)
        .map_err(|_| format!("Invalid destination square {destination_text}."))?;
    let mut prefix = &base[..base.len() - 2];
    let piece = match prefix.chars().next() {
        Some(ch @ ('K' | 'Q' | 'R' | 'B' | 'N')) => {
            prefix = &prefix[ch.len_utf8()..];
            parse_piece(ch)?
        }
        _ => Piece::Pawn,
    };
    let capture = prefix.contains('x');
    let disambiguation: String = prefix.chars().filter(|ch| *ch != 'x').collect();

    let candidates: Vec<ChessMove> = legal
        .into_iter()
        .filter(|mv| {
            if mv.get_dest() != destination || board.piece_on(mv.get_source()) != Some(piece) {
                return false;
            }
            if promotion.is_some() && mv.get_promotion() != promotion {
                return false;
            }
            if promotion.is_none() && mv.get_promotion().is_some() {
                return false;
            }
            let source_name = mv.get_source().to_string();
            let source_file = source_name.chars().next().unwrap_or(' ');
            let source_rank = source_name.chars().nth(1).unwrap_or(' ');
            if disambiguation
                .chars()
                .any(|ch| ch.is_ascii_lowercase() && ch != source_file)
            {
                return false;
            }
            if disambiguation
                .chars()
                .any(|ch| ch.is_ascii_digit() && ch != source_rank)
            {
                return false;
            }
            let is_capture = board.piece_on(destination).is_some()
                || (piece == Piece::Pawn
                    && source_file != destination_text.chars().next().unwrap_or(' '));
            is_capture == capture
        })
        .collect();

    match candidates.as_slice() {
        [mv] => Ok(*mv),
        [] => Err(format!("No legal move matches this SAN token in {board}.")),
        _ => Err(format!(
            "Move is ambiguous in {board}; the PGN needs a SAN disambiguator."
        )),
    }
}

fn parse_piece(ch: char) -> Result<Piece, String> {
    match ch.to_ascii_uppercase() {
        'K' => Ok(Piece::King),
        'Q' => Ok(Piece::Queen),
        'R' => Ok(Piece::Rook),
        'B' => Ok(Piece::Bishop),
        'N' => Ok(Piece::Knight),
        _ => Err(format!("Unsupported piece or promotion: {ch}.")),
    }
}

pub const CAPTURED_PIECE_ORDER: [Piece; 5] = [
    Piece::Pawn,
    Piece::Knight,
    Piece::Bishop,
    Piece::Rook,
    Piece::Queen,
];

pub fn san_for_move(board: &Board, mv: ChessMove) -> String {
    let piece = board
        .piece_on(mv.get_source())
        .expect("legal move has a piece");
    let capture = board.piece_on(mv.get_dest()).is_some()
        || (piece == Piece::Pawn && mv.get_source().get_file() != mv.get_dest().get_file());
    let mut san = if piece == Piece::King
        && mv
            .get_source()
            .get_file()
            .to_index()
            .abs_diff(mv.get_dest().get_file().to_index())
            > 1
    {
        if mv.get_dest().get_file().to_index() > mv.get_source().get_file().to_index() {
            "O-O".to_string()
        } else {
            "O-O-O".to_string()
        }
    } else {
        let mut value = String::new();
        if piece != Piece::Pawn {
            value.push(match piece {
                Piece::King => 'K',
                Piece::Queen => 'Q',
                Piece::Rook => 'R',
                Piece::Bishop => 'B',
                Piece::Knight => 'N',
                Piece::Pawn => unreachable!(),
            });
            let alternatives = MoveGen::new_legal(board)
                .filter(|other| {
                    *other != mv
                        && other.get_dest() == mv.get_dest()
                        && board.piece_on(other.get_source()) == Some(piece)
                })
                .collect::<Vec<_>>();
            if !alternatives.is_empty() {
                let same_file = alternatives
                    .iter()
                    .any(|other| other.get_source().get_file() == mv.get_source().get_file());
                let same_rank = alternatives
                    .iter()
                    .any(|other| other.get_source().get_rank() == mv.get_source().get_rank());
                if !same_file {
                    value.push((b'a' + mv.get_source().get_file().to_index() as u8) as char);
                } else if !same_rank {
                    value.push((b'1' + mv.get_source().get_rank().to_index() as u8) as char);
                } else {
                    value.push_str(&mv.get_source().to_string());
                }
            }
        } else if capture {
            value.push((b'a' + mv.get_source().get_file().to_index() as u8) as char);
        }
        if capture {
            value.push('x');
        }
        value.push_str(&mv.get_dest().to_string());
        if let Some(promotion) = mv.get_promotion() {
            value.push('=');
            value.push(match promotion {
                Piece::Queen => 'Q',
                Piece::Rook => 'R',
                Piece::Bishop => 'B',
                Piece::Knight => 'N',
                Piece::King | Piece::Pawn => unreachable!(),
            });
        }
        value
    };
    let next = board.make_move_new(mv);
    if next.status() == BoardStatus::Checkmate {
        san.push('#');
    } else if next.checkers().popcnt() > 0 {
        san.push('+');
    }
    san
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MaterialState {
    /// Opponent pieces captured by White, ordered by `CAPTURED_PIECE_ORDER`.
    pub captured_by_white: [u8; 5],
    /// Opponent pieces captured by Black, ordered by `CAPTURED_PIECE_ORDER`.
    pub captured_by_black: [u8; 5],
    /// White material minus Black material using P=1, N=3, B=3, R=5, Q=9.
    pub material_diff: i32,
}

impl MaterialState {
    pub fn captured_by(&self, side: Color) -> &[u8; 5] {
        match side {
            Color::White => &self.captured_by_white,
            Color::Black => &self.captured_by_black,
        }
    }

    /// Positive material advantage for `side`, or `0` if tied or behind.
    pub fn advantage_for(&self, side: Color) -> i32 {
        match side {
            Color::White => self.material_diff.max(0),
            Color::Black => (-self.material_diff).max(0),
        }
    }

    pub fn from_history(start: Board, moves: &[ChessMove]) -> Self {
        let mut board = start;
        let mut promoted = [false; 64];
        let mut captured_by_white = [0u8; 5];
        let mut captured_by_black = [0u8; 5];

        for &mv in moves {
            let src = mv.get_source();
            let dst = mv.get_dest();
            let mover = board.side_to_move();
            let moving_piece = board.piece_on(src);
            let target_piece = board.piece_on(dst);

            let captured_piece = if let Some(piece) = target_piece {
                if promoted[dst.to_index()] {
                    Some(Piece::Pawn)
                } else {
                    Some(piece)
                }
            } else if moving_piece == Some(Piece::Pawn) && src.get_file() != dst.get_file() {
                // En passant capture: destination square is empty before the move.
                Some(Piece::Pawn)
            } else {
                None
            };

            if let Some(piece) = captured_piece {
                if let Some(index) = piece_order_index(piece) {
                    match mover {
                        Color::White => captured_by_white[index] += 1,
                        Color::Black => captured_by_black[index] += 1,
                    }
                }
            }

            let was_promoted = promoted[src.to_index()];
            promoted[src.to_index()] = false;
            promoted[dst.to_index()] = mv.get_promotion().is_some() || was_promoted;

            board = board.make_move_new(mv);
        }

        let material_diff =
            board_material(&board, Color::White) - board_material(&board, Color::Black);
        Self {
            captured_by_white,
            captured_by_black,
            material_diff,
        }
    }
}

fn piece_order_index(piece: Piece) -> Option<usize> {
    match piece {
        Piece::Pawn => Some(0),
        Piece::Knight => Some(1),
        Piece::Bishop => Some(2),
        Piece::Rook => Some(3),
        Piece::Queen => Some(4),
        Piece::King => None,
    }
}

pub fn piece_value(piece: Piece) -> i32 {
    match piece {
        Piece::Pawn => 1,
        Piece::Knight | Piece::Bishop => 3,
        Piece::Rook => 5,
        Piece::Queen => 9,
        Piece::King => 0,
    }
}

fn board_material(board: &Board, side: Color) -> i32 {
    let side_bb = board.color_combined(side);
    CAPTURED_PIECE_ORDER
        .iter()
        .map(|&piece| (board.pieces(piece) & side_bb).popcnt() as i32 * piece_value(piece))
        .sum()
}

pub fn square_at(row: usize, col: usize) -> Square {
    Square::make_square(Rank::from_index(7 - row), File::from_index(col))
}

#[cfg(test)]
mod tests {
    use super::{Game, san_for_move};
    use chess::{MoveGen, Square};

    #[test]
    fn parses_the_uploaded_chess_com_game() {
        let pgn = r#"
            [White "AtomicSamurai0"]
            [Black "nemanjar09"]
            [Result "0-1"]

            1. e4 e5 2. Nf3 Nc6 3. Bb5 Nf6 4. O-O Bc5 5. c3 O-O 6. Re1 a6
            7. Ba4 d6 8. d4 Bb6 9. d5 Ne7 10. h3 Bd7 11. Bg5 Ng6 12. Bxf6 gxf6
            13. Bc2 Kh8 14. Nbd2 Rg8 15. Nc4 Ba7 16. Kh2 Nf4 17. g3 Nxh3
            18. Ne3 Nxf2 19. Qe2 Ng4+ 20. Nxg4 Bxg4 21. Qe3 Bxe3 22. Rxe3 Bxf3
            23. Rxf3 f5 24. exf5 Qf6 25. Raf1 Qh6+ 26. Kg2 Qd2+ 27. R1f2 Qxd5
            28. f6 Rg5 29. Bb3 Qc6 30. Bxf7 Rf8 31. Bb3 Rxf6 32. Kg1 Rxf3
            33. Rxf3 Qxf3 0-1
        "#;

        let game = Game::parse_pgn(pgn).expect("the supplied PGN should import");
        assert_eq!(game.white, "AtomicSamurai0");
        assert_eq!(game.black, "nemanjar09");
        assert_eq!(game.san_moves.len(), 66);
        assert!(game.san_moves.iter().any(|mv| mv == "Nbd2"));
        assert!(game.san_moves.iter().any(|mv| mv == "Raf1"));
        assert!(game.san_moves.iter().any(|mv| mv == "R1f2"));
        assert_eq!(game.san_moves.last().map(String::as_str), Some("Qxf3"));
        let final_position = game.positions.last().expect("final position").to_string();
        assert_eq!(
            final_position
                .split_whitespace()
                .take(4)
                .collect::<Vec<_>>()
                .join(" "),
            "7k/1pp4p/p2p4/4p1r1/8/1BP2qP1/PP6/6K1 w - -"
        );
    }

    #[test]
    fn formats_variation_capture_with_normal_san() {
        let game = Game::parse_pgn("1. e4 e5 2. Nf3 Nc6 3. Bb5 a6").unwrap();
        let board = game.positions[6];
        let capture = MoveGen::new_legal(&board)
            .find(|mv| mv.get_source() == Square::B5 && mv.get_dest() == Square::C6)
            .unwrap();
        assert_eq!(san_for_move(&board, capture), "Bxc6");
    }

    #[test]
    fn recognizes_a_resignation_result_for_the_game_end_sound() {
        let game = Game::parse_pgn("[Result \"1-0\"]\n[Termination \"resignation\"]\n\n1. e4 1-0")
            .unwrap();
        assert!(game.ended_by_resignation);
    }

    #[test]
    fn decisive_result_without_mate_is_treated_as_resignation() {
        let game = Game::parse_pgn("1. e4 1-0").unwrap();
        assert!(game.ended_by_resignation);
    }

    #[test]
    fn captures_and_material_track_normal_captures_and_history_slices() {
        use super::MaterialState;
        use chess::Color;

        let game = Game::parse_pgn("1. e4 d5 2. exd5 Qxd5 3. Nc3 Qa5 4. d4 c6").unwrap();
        let start = game.positions[0];

        // Start position: nothing captured, equal material.
        let m0 = MaterialState::from_history(start, &game.moves[..0]);
        assert_eq!(m0.captured_by_white, [0, 0, 0, 0, 0]);
        assert_eq!(m0.captured_by_black, [0, 0, 0, 0, 0]);
        assert_eq!(m0.advantage_for(Color::White), 0);
        assert_eq!(m0.advantage_for(Color::Black), 0);

        // After 2. exd5 (ply 3): White has captured a Black pawn, +1.
        let m3 = MaterialState::from_history(start, &game.moves[..3]);
        assert_eq!(m3.captured_by_white, [1, 0, 0, 0, 0]);
        assert_eq!(m3.captured_by_black, [0, 0, 0, 0, 0]);
        assert_eq!(m3.advantage_for(Color::White), 1);
        assert_eq!(m3.advantage_for(Color::Black), 0);

        // After 2... Qxd5 (ply 4): each side captured one pawn, material equal.
        let m4 = MaterialState::from_history(start, &game.moves[..4]);
        assert_eq!(m4.captured_by_white, [1, 0, 0, 0, 0]);
        assert_eq!(m4.captured_by_black, [1, 0, 0, 0, 0]);
        assert_eq!(m4.advantage_for(Color::White), 0);
        assert_eq!(m4.advantage_for(Color::Black), 0);
    }

    #[test]
    fn captures_handle_en_passant_for_white_and_black() {
        use super::MaterialState;
        use chess::Color;

        let white_ep = Game::parse_pgn("1. e4 a6 2. e5 d5 3. exd6").unwrap();
        let state = MaterialState::from_history(white_ep.positions[0], &white_ep.moves);
        assert_eq!(state.captured_by_white, [1, 0, 0, 0, 0]);
        assert_eq!(state.captured_by_black, [0, 0, 0, 0, 0]);
        assert_eq!(state.advantage_for(Color::White), 1);
        assert_eq!(state.advantage_for(Color::Black), 0);

        let black_ep = Game::parse_pgn("1. a3 e5 2. h3 e4 3. d4 exd3").unwrap();
        let state = MaterialState::from_history(black_ep.positions[0], &black_ep.moves);
        assert_eq!(state.captured_by_white, [0, 0, 0, 0, 0]);
        assert_eq!(state.captured_by_black, [1, 0, 0, 0, 0]);
        assert_eq!(state.advantage_for(Color::White), 0);
        assert_eq!(state.advantage_for(Color::Black), 1);
    }

    #[test]
    fn promotion_updates_material_and_captured_promoted_piece_shows_as_pawn() {
        use super::MaterialState;
        use chess::Color;

        let pgn = r#"
            [FEN "r6k/4P3/8/8/8/8/8/4K3 w - - 0 1"]
            1. e8=Q+ Rxe8+
        "#;
        let game = Game::parse_pgn(pgn).expect("valid promotion PGN");
        let start = game.positions[0];

        // After 1. e8=Q+: no capture yet, White gained +8 (pawn -> queen) vs Black's rook => +4.
        let after_promo = MaterialState::from_history(start, &game.moves[..1]);
        assert_eq!(after_promo.captured_by_white, [0, 0, 0, 0, 0]);
        assert_eq!(after_promo.captured_by_black, [0, 0, 0, 0, 0]);
        assert_eq!(after_promo.advantage_for(Color::White), 4);
        assert_eq!(after_promo.advantage_for(Color::Black), 0);

        // After 1... Rxe8+: promoted queen shows as a captured pawn, Black leads by rook (5).
        let after_capture = MaterialState::from_history(start, &game.moves[..2]);
        assert_eq!(after_capture.captured_by_white, [0, 0, 0, 0, 0]);
        assert_eq!(after_capture.captured_by_black, [1, 0, 0, 0, 0]);
        assert_eq!(after_capture.advantage_for(Color::White), 0);
        assert_eq!(after_capture.advantage_for(Color::Black), 5);
    }

    #[test]
    fn moved_promoted_piece_still_shows_as_pawn_when_captured_and_promo_capture_records_target() {
        use super::MaterialState;
        use chess::Color;

        let pgn = r#"
            [FEN "r4r1k/4P3/8/8/8/8/8/4K3 w - - 0 1"]
            1. exf8=Q+ Rxf8
        "#;
        let game = Game::parse_pgn(pgn).expect("valid promo capture PGN");
        let start = game.positions[0];

        // After 1. exf8=Q+: White captured a Rook, material is Q (9) vs R (5) => White +4.
        let after_promo_capture = MaterialState::from_history(start, &game.moves[..1]);
        assert_eq!(after_promo_capture.captured_by_white, [0, 0, 0, 1, 0]);
        assert_eq!(after_promo_capture.captured_by_black, [0, 0, 0, 0, 0]);
        assert_eq!(after_promo_capture.advantage_for(Color::White), 4);

        // After 1... Rxf8: Black captured the promoted Queen -> recorded as Pawn, Black +5.
        let after_recapture = MaterialState::from_history(start, &game.moves[..2]);
        assert_eq!(after_recapture.captured_by_white, [0, 0, 0, 1, 0]);
        assert_eq!(after_recapture.captured_by_black, [1, 0, 0, 0, 0]);
        assert_eq!(after_recapture.advantage_for(Color::Black), 5);

        // Promoted piece moves to a new square before getting captured.
        let move_pgn = r#"
            [FEN "7k/4P3/8/8/8/8/1r6/4K3 w - - 0 1"]
            1. e8=Q+ Kg7 2. Qe2 Rxe2+
        "#;
        let moved = Game::parse_pgn(move_pgn).expect("valid moved promo PGN");
        let moved_state = MaterialState::from_history(moved.positions[0], &moved.moves);
        assert_eq!(moved_state.captured_by_black, [1, 0, 0, 0, 0]);
        assert_eq!(moved_state.advantage_for(Color::Black), 5);
    }
}
