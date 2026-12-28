use chess::{Board, Color, MoveGen};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const MULTI_PV: usize = 3;
const WORKER_HASH_MB: usize = 32;

#[derive(Clone, Debug)]
pub struct Position {
    pub board: Board,
    pub starting_fen: String,
    pub moves_uci: Vec<String>,
}

impl Position {
    pub fn uci_position_command(&self) -> String {
        if self.moves_uci.is_empty() {
            format!("position fen {}", self.starting_fen)
        } else {
            format!(
                "position fen {} moves {}",
                self.starting_fen,
                self.moves_uci.join(" ")
            )
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchLimit {
    MoveTime(u32),
    Depth(u8),
}

impl SearchLimit {
    pub fn label(self) -> String {
        match self {
            Self::MoveTime(ms) => format!("{ms} ms per position"),
            Self::Depth(depth) => format!("Depth {depth}"),
        }
    }

    fn go_command(self) -> String {
        match self {
            Self::MoveTime(ms) => format!("go movetime {}", ms.clamp(100, 10_000)),
            Self::Depth(depth) => format!("go depth {}", depth.clamp(4, 24)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalResult {
    WhiteWins,
    BlackWins,
    Draw,
}

impl TerminalResult {
    pub fn label(self) -> &'static str {
        match self {
            Self::WhiteWins => "White wins (checkmate)",
            Self::BlackWins => "Black wins (checkmate)",
            Self::Draw => "Draw (stalemate)",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub rank: usize,
    pub white_score_cp: Option<i32>,
    pub white_mate_in: Option<i32>,
    pub principal_variation: String,
    pub best_move: String,
}

impl Candidate {
    pub fn score_label(&self) -> String {
        if let Some(mate) = self.white_mate_in {
            return if mate > 0 {
                format!("M{mate}")
            } else {
                format!("-M{}", mate.unsigned_abs())
            };
        }
        self.white_score_cp
            .map_or_else(|| "--".into(), |cp| format!("{:+.2}", cp as f32 / 100.0))
    }
}

#[derive(Clone, Debug)]
pub struct Analysis {
    pub depth: u32,
    pub candidates: Vec<Candidate>,
    pub white_score_cp: Option<i32>,
    pub white_mate_in: Option<i32>,
    pub terminal: Option<TerminalResult>,
}

impl Analysis {
    pub fn score_label(&self) -> String {
        if let Some(terminal) = self.terminal {
            return terminal.label().into();
        }
        if let Some(mate) = self.white_mate_in {
            return if mate > 0 {
                format!("M{mate}")
            } else {
                format!("-M{}", mate.unsigned_abs())
            };
        }
        self.white_score_cp
            .map_or_else(|| "--".into(), |cp| format!("{:+.2}", cp as f32 / 100.0))
    }

    pub fn white_advantage(&self) -> f32 {
        match self.terminal {
            Some(TerminalResult::WhiteWins) => return 0.99,
            Some(TerminalResult::BlackWins) => return 0.01,
            Some(TerminalResult::Draw) => return 0.5,
            None => {}
        }
        if let Some(mate) = self.white_mate_in {
            return if mate > 0 { 0.99 } else { 0.01 };
        }
        let pawns = self.white_score_cp.unwrap_or(0) as f32 / 100.0;
        1.0 / (1.0 + (-pawns / 2.5).exp())
    }
}

pub fn terminal_analysis(board: Board) -> Option<Analysis> {
    if MoveGen::new_legal(&board).next().is_some() {
        return None;
    }
    let terminal = if board.checkers().popcnt() > 0 {
        match board.side_to_move() {
            Color::White => TerminalResult::BlackWins,
            Color::Black => TerminalResult::WhiteWins,
        }
    } else {
        TerminalResult::Draw
    };
    Some(Analysis {
        depth: 0,
        candidates: Vec::new(),
        white_score_cp: None,
        white_mate_in: None,
        terminal: Some(terminal),
    })
}

fn score_to_white(value: i32, side_to_move: Color) -> i32 {
    if side_to_move == Color::White {
        value
    } else {
        -value
    }
}

pub fn analyze_positions(
    executable: &Path,
    positions: &[Position],
    limit: SearchLimit,
    cancelled: Arc<AtomicBool>,
    mut on_progress: impl FnMut(usize, usize, usize, &Analysis),
) -> Result<Option<Vec<Analysis>>, String> {
    if positions.is_empty() {
        return Err("There are no positions to analyze.".into());
    }
    let worker_count = thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .min(8)
        .min(positions.len());
    let next_position = Arc::new(AtomicUsize::new(0));
    let (sender, receiver) = mpsc::channel();
    let total = positions.len();

    thread::scope(|scope| -> Result<Option<Vec<Analysis>>, String> {
        for _ in 0..worker_count {
            let sender = sender.clone();
            let next_position = Arc::clone(&next_position);
            let cancelled = Arc::clone(&cancelled);
            scope.spawn(move || {
                let result = analyze_worker(
                    executable,
                    positions,
                    limit,
                    next_position,
                    cancelled.clone(),
                    sender.clone(),
                );
                if let Err(error) = result {
                    let _ = sender.send(Err(error));
                }
            });
        }
        drop(sender);

        let mut analyses: Vec<Option<Analysis>> = vec![None; total];
        let mut completed = 0;
        let mut first_error = None;
        for result in receiver {
            match result {
                Ok((index, analysis)) => {
                    completed += 1;
                    analyses[index] = Some(analysis);
                    on_progress(index, completed, total, analyses[index].as_ref().unwrap());
                }
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        if cancelled.load(Ordering::SeqCst) {
            return Ok(None);
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        analyses
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .map(Some)
            .ok_or_else(|| "Stockfish workers stopped before every position was analyzed.".into())
    })
}

fn analyze_worker(
    executable: &Path,
    positions: &[Position],
    limit: SearchLimit,
    next_position: Arc<AtomicUsize>,
    cancelled: Arc<AtomicBool>,
    sender: mpsc::Sender<Result<(usize, Analysis), String>>,
) -> Result<(), String> {
    let mut process = UciProcess::spawn(executable)?;
    let result = run_worker(
        &mut process,
        positions,
        limit,
        next_position,
        cancelled.clone(),
        &sender,
    );
    if cancelled.load(Ordering::SeqCst) {
        process.terminate();
        return Ok(());
    }
    result?;
    process.shutdown();
    Ok(())
}

fn run_worker(
    process: &mut UciProcess,
    positions: &[Position],
    limit: SearchLimit,
    next_position: Arc<AtomicUsize>,
    cancelled: Arc<AtomicBool>,
    sender: &mpsc::Sender<Result<(usize, Analysis), String>>,
) -> Result<(), String> {
    if !process.write_line("uci")? || !process.wait_for("uciok", &cancelled)? {
        return Ok(());
    }
    process.write_line(&format!(
        "setoption name Threads value 1\nsetoption name Hash value {WORKER_HASH_MB}\nsetoption name MultiPV value {MULTI_PV}\nisready"
    ))?;
    if !process.wait_for("readyok", &cancelled)? {
        return Ok(());
    }

    loop {
        if cancelled.load(Ordering::SeqCst) {
            return Ok(());
        }
        let index = next_position.fetch_add(1, Ordering::Relaxed);
        let Some(position) = positions.get(index) else {
            break;
        };
        let analysis = match terminal_analysis(position.board) {
            Some(analysis) => analysis,
            None => {
                process.write_line(&format!(
                    "{}\n{}",
                    position.uci_position_command(),
                    limit.go_command()
                ))?;
                let Some(analysis) = read_analysis(process, position.board, &cancelled)? else {
                    return Ok(());
                };
                analysis
            }
        };
        if sender.send(Ok((index, analysis))).is_err() {
            break;
        }
    }
    Ok(())
}

struct UciProcess {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<String>,
    reader: Option<JoinHandle<()>>,
}

impl UciProcess {
    fn spawn(executable: &Path) -> Result<Self, String> {
        let mut child = Command::new(executable)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("Could not start Stockfish: {error}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or("Could not open Stockfish input.")?;
        let stdout = child
            .stdout
            .take()
            .ok_or("Could not open Stockfish output.")?;
        let (sender, lines) = mpsc::channel();
        let reader = thread::spawn(move || {
            let mut output = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match output.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if sender.send(line.trim_end().to_string()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        Ok(Self {
            child,
            stdin,
            lines,
            reader: Some(reader),
        })
    }

    fn write_line(&mut self, text: &str) -> Result<bool, String> {
        self.stdin
            .write_all(text.as_bytes())
            .and_then(|_| self.stdin.write_all(b"\n"))
            .map(|_| true)
            .map_err(|error| format!("Could not send a command to Stockfish: {error}"))
    }

    fn read_line(&mut self, cancelled: &AtomicBool) -> Result<Option<String>, String> {
        loop {
            if cancelled.load(Ordering::SeqCst) {
                self.terminate();
                return Ok(None);
            }
            match self.lines.recv_timeout(Duration::from_millis(20)) {
                Ok(line) => return Ok(Some(line)),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("Stockfish closed the output before returning a move.".into());
                }
            }
        }
    }

    fn wait_for(&mut self, expected: &str, cancelled: &AtomicBool) -> Result<bool, String> {
        loop {
            let Some(line) = self.read_line(cancelled)? else {
                return Ok(false);
            };
            if line.trim() == expected {
                return Ok(true);
            }
        }
    }

    fn terminate(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }

    fn shutdown(&mut self) {
        let _ = self.stdin.write_all(b"quit\n");
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Drop for UciProcess {
    fn drop(&mut self) {
        if self.reader.is_some() {
            self.terminate();
        }
    }
}

fn read_analysis(
    process: &mut UciProcess,
    board: Board,
    cancelled: &AtomicBool,
) -> Result<Option<Analysis>, String> {
    let mut lines = Vec::new();
    loop {
        let Some(line) = process.read_line(cancelled)? else {
            return Ok(None);
        };
        let is_bestmove = line.split_whitespace().next() == Some("bestmove");
        lines.push(line);
        if is_bestmove {
            return Ok(Some(parse_analysis_lines(board, &lines)));
        }
    }
}

fn parse_analysis_lines(board: Board, lines: &[String]) -> Analysis {
    let mut depth = 0;
    let mut candidates: BTreeMap<usize, Candidate> = BTreeMap::new();
    for line in lines {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.first() != Some(&"info") {
            continue;
        }
        if let Some(i) = words.iter().position(|w| *w == "depth") {
            depth = depth.max(words.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(0));
        }
        let rank = words
            .iter()
            .position(|w| *w == "multipv")
            .and_then(|i| words.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(1usize);
        if rank > MULTI_PV {
            continue;
        }
        let score_i = words.iter().position(|w| *w == "score");
        let pv_i = words.iter().position(|w| *w == "pv");
        if let (Some(si), Some(pi)) = (score_i, pv_i) {
            let kind = words.get(si + 1).copied().unwrap_or("cp");
            let value: i32 = words.get(si + 2).and_then(|v| v.parse().ok()).unwrap_or(0);
            let white_pov = score_to_white(value, board.side_to_move());
            let pv = words[pi + 1..].join(" ");
            candidates.insert(
                rank,
                Candidate {
                    rank,
                    white_score_cp: (kind != "mate").then_some(white_pov),
                    white_mate_in: (kind == "mate").then_some(white_pov),
                    best_move: pv.split_whitespace().next().unwrap_or("").into(),
                    principal_variation: pv,
                },
            );
        }
    }
    let candidates: Vec<_> = candidates.into_values().collect();
    let best = candidates.first();
    let white_score_cp = best.and_then(|c| c.white_score_cp);
    let white_mate_in = best.and_then(|c| c.white_mate_in);
    Analysis {
        depth,
        candidates,
        white_score_cp,
        white_mate_in,
        terminal: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Position, SearchLimit, TerminalResult, parse_analysis_lines, score_to_white,
        terminal_analysis,
    };
    use chess::{Board, Color, MoveGen};
    use std::str::FromStr;

    #[test]
    fn score_is_always_converted_to_white_pov() {
        assert_eq!(score_to_white(175, Color::White), 175);
        assert_eq!(score_to_white(175, Color::Black), -175);
        assert_eq!(score_to_white(-80, Color::Black), 80);
    }

    #[test]
    fn checkmate_reports_the_winner_and_white_eval_bar_side() {
        let board = Board::from_str("7k/6Q1/5K2/8/8/8/8/8 b - - 0 1").unwrap();
        let result = terminal_analysis(board).unwrap();
        assert_eq!(result.terminal, Some(TerminalResult::WhiteWins));
        assert_eq!(result.score_label(), "White wins (checkmate)");
        assert!(result.white_advantage() > 0.98);
        assert!(result.candidates.is_empty());
    }

    #[test]
    fn stalemate_reports_draw_and_centered_eval_bar() {
        let board = Board::from_str("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1").unwrap();
        let result = terminal_analysis(board).unwrap();
        assert_eq!(result.terminal, Some(TerminalResult::Draw));
        assert_eq!(result.score_label(), "Draw (stalemate)");
        assert_eq!(result.white_advantage(), 0.5);
        assert!(result.candidates.is_empty());
    }

    #[test]
    fn parser_keeps_one_candidate_when_fewer_than_multipv_are_available() {
        let board = Board::from_str("1r5k/8/8/8/8/8/1b1n4/K7 w - - 0 1").unwrap();
        assert_eq!(MoveGen::new_legal(&board).count(), 1);
        let lines = vec![
            "info depth 12 multipv 1 score cp 34 pv e2e4 e7e5".to_string(),
            "bestmove e2e4".to_string(),
        ];
        let analysis = parse_analysis_lines(board, &lines);
        assert_eq!(analysis.candidates.len(), 1);
        assert_eq!(analysis.candidates[0].best_move, "e2e4");
        assert_eq!(analysis.white_score_cp, Some(34));
    }

    #[test]
    fn position_command_includes_game_history_for_repetition_detection() {
        let position = Position {
            board: Board::default(),
            starting_fen: Board::default().to_string(),
            moves_uci: vec!["g1f3".into(), "g8f6".into()],
        };
        assert!(
            position
                .uci_position_command()
                .ends_with(" moves g1f3 g8f6")
        );
        assert!(
            SearchLimit::MoveTime(500)
                .go_command()
                .contains("movetime 500")
        );
    }
}
