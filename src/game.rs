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
        Ok(Self {
            positions,
            moves,
            san_moves,
            white,
            black,
            started_from_custom_fen,
            ended_by_resignation,
        })
    }

    pub fn truncate_at(&mut self, ply: usize) {
        self.moves.truncate(ply);
        self.san_moves.truncate(ply);
        self.positions.truncate(ply + 1);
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

pub fn square_at(row: usize, col: usize) -> Square {
    Square::make_square(Rank::from_index(7 - row), File::from_index(col))
}

#[cfg(test)]
mod tests {
    use super::Game;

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
}
