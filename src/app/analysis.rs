use super::{ReviewApp, uci_move};
use crate::variations::PositionRef;
use crate::{engine, game::Game};
use gpui::Context;
use rfd::FileDialog;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

enum AnalysisUpdate {
    Progress {
        run_id: u64,
        position_index: usize,
        done: usize,
        total: usize,
        analysis: engine::Analysis,
    },
    Finished {
        run_id: u64,
        result: Result<Option<Vec<engine::Analysis>>, String>,
    },
}

struct LiveAnalysisUpdate {
    run_id: u64,
    target: PositionRef,
    result: Result<Option<engine::Analysis>, String>,
}

impl ReviewApp {
    pub(super) fn choose_engine(&mut self, cx: &mut Context<Self>) {
        if self.analysis_progress.is_some() {
            self.notice = "Wait for whole-game analysis to finish before changing engines.".into();
            self.notice_is_error = true;
            cx.notify();
            return;
        }
        let Some(path) = FileDialog::new()
            .add_filter("Stockfish executable", &["exe"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        let previous_eval = self.current_eval();
        let previous_eval_label = self.current_eval_label();
        self.engine_path = Some(path);
        self.invalidate_analysis_run();
        self.eval_transition_from = previous_eval;
        self.eval_transition_label = previous_eval_label;
        self.eval_transition_id = self.eval_transition_id.wrapping_add(1);
        self.analysis = vec![None; self.game.positions.len()];
        self.has_game_analysis = false;
        self.accuracy = None;
        self.accuracy_depth = None;
        self.analysis_progress = None;
        self.analysis_error = None;
        self.notice = "Engine selected".into();
        self.notice_is_error = false;
        cx.notify();
    }

    pub(super) fn analyze_game(&mut self, cx: &mut Context<Self>) {
        if !can_start_analysis(self.pgn_loaded, self.active_analysis_run_id) {
            return;
        }
        if self.is_dashboard_engine_busy() {
            self.analysis_error =
                Some("Wait for or cancel the Dashboard analysis batch first.".into());
            cx.notify();
            return;
        }
        self.openings.cancel_engine_jobs();
        let cache_key = game_cache_key(&self.game);
        if let Some(results) = load_cached_analysis(&cache_key, self.game.positions.len()) {
            self.accuracy = calculate_game_accuracy(&self.game, &results);
            self.analysis = results.into_iter().map(Some).collect();
            self.has_game_analysis = true;
            self.analysis_error = None;
            self.analysis_progress = None;
            cx.notify();
            return;
        }
        let Some(executable) = self.engine_path.clone() else {
            self.analysis_error = Some("Choose Stockfish first.".into());
            cx.notify();
            return;
        };
        let previous_eval = self.current_eval();
        let previous_eval_label = self.current_eval_label();
        self.cancel_live_analysis();
        let accuracy_depth = self.game.has_result.then(|| match self.search_limit {
            engine::SearchLimit::Depth(depth) => depth,
            engine::SearchLimit::MoveTime(_) => 12,
        });
        let limit = accuracy_depth.map_or(self.search_limit, engine::SearchLimit::Depth);
        let positions = analysis_positions(&self.game);
        let total = positions.len();
        let run_id = self.next_analysis_run_id;
        self.next_analysis_run_id = self.next_analysis_run_id.wrapping_add(1);
        self.active_analysis_run_id = Some(run_id);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.analysis_cancel = Some(Arc::clone(&cancelled));
        self.eval_transition_from = previous_eval;
        self.eval_transition_label = previous_eval_label;
        self.eval_transition_id = self.eval_transition_id.wrapping_add(1);
        self.analysis = vec![None; total];
        self.has_game_analysis = false;
        self.accuracy = None;
        self.accuracy_depth = accuracy_depth;
        self.analysis_error = None;
        self.analysis_progress = Some((0, total));
        let (sender, receiver) = async_channel::unbounded();
        std::thread::spawn(move || {
            let result = engine::analyze_positions(
                &executable,
                &positions,
                limit,
                cancelled,
                |position_index, done, total, analysis| {
                    let _ = sender.send_blocking(AnalysisUpdate::Progress {
                        run_id,
                        position_index,
                        done,
                        total,
                        analysis: analysis.clone(),
                    });
                },
            );
            let _ = sender.send_blocking(AnalysisUpdate::Finished { run_id, result });
        });
        cx.spawn(async move |this, cx| {
            while let Ok(update) = receiver.recv().await {
                let finished = matches!(&update, AnalysisUpdate::Finished { .. });
                let _ = this.update(cx, |app, cx| {
                    let update_run_id = match &update {
                        AnalysisUpdate::Progress { run_id, .. }
                        | AnalysisUpdate::Finished { run_id, .. } => *run_id,
                    };
                    if !accepts_analysis_update(app.active_analysis_run_id, update_run_id) {
                        return;
                    }
                    match update {
                        AnalysisUpdate::Progress {
                            position_index,
                            done,
                            total,
                            analysis,
                            ..
                        } => {
                            app.analysis_progress = Some((done, total));
                            let previous_eval = app.eval_at(position_index);
                            if let Some(slot) = app.analysis.get_mut(position_index) {
                                *slot = Some(analysis);
                            }
                            if position_index == app.current_ply {
                                app.eval_transition_from = previous_eval;
                                app.eval_transition_id = app.eval_transition_id.wrapping_add(1);
                            }
                        }
                        AnalysisUpdate::Finished {
                            result: Ok(Some(results)),
                            ..
                        } => {
                            app.accuracy = calculate_game_accuracy(&app.game, &results);
                            save_cached_analysis(&cache_key, &results);
                            app.analysis = results.into_iter().map(Some).collect();
                            app.has_game_analysis = true;
                            app.analysis_progress = None;
                            app.active_analysis_run_id = None;
                            app.analysis_cancel = None;
                        }
                        AnalysisUpdate::Finished {
                            result: Ok(None), ..
                        } => {
                            app.analysis_progress = None;
                            app.active_analysis_run_id = None;
                            app.analysis_cancel = None;
                            app.analysis_error = Some("Analysis did not finish.".into());
                        }
                        AnalysisUpdate::Finished {
                            result: Err(error), ..
                        } => {
                            app.analysis_progress = None;
                            app.active_analysis_run_id = None;
                            app.analysis_cancel = None;
                            app.analysis_error = Some(error);
                        }
                    }
                    cx.notify();
                });
                if finished {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn start_live_analysis(&mut self, cx: &mut Context<Self>) {
        self.cancel_live_analysis();
        self.live_analysis_error = None;
        if !self.live_analysis_enabled || self.analysis_progress.is_some() {
            return;
        }
        let Some(executable) = self.engine_path.clone() else {
            self.live_analysis_error = Some("Choose Stockfish first.".into());
            return;
        };
        let target = self.current_position_ref();
        if self.current_analysis().is_some() {
            return;
        }
        let board = self.current_board();
        if let Some(terminal) = engine::terminal_analysis(board) {
            self.store_live_analysis(target, terminal);
            return;
        }
        let Some(position) = self.engine_position(target) else {
            self.live_analysis_error = Some("Could not build the current position history.".into());
            return;
        };
        let run_id = self.next_analysis_run_id;
        self.next_analysis_run_id = self.next_analysis_run_id.wrapping_add(1);
        self.active_live_run_id = Some(run_id);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.live_analysis_cancel = Some(Arc::clone(&cancelled));
        let limit = self.search_limit;
        let (sender, receiver) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let result = engine::analyze_positions(
                &executable,
                &[position],
                limit,
                cancelled,
                |_, _, _, _| {},
            )
            .map(|results| results.and_then(|mut results| results.pop()));
            let _ = sender.send_blocking(LiveAnalysisUpdate {
                run_id,
                target,
                result,
            });
        });
        cx.spawn(async move |this, cx| {
            let Ok(update) = receiver.recv().await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if !accepts_live_analysis_update(
                    app.active_live_run_id,
                    update.run_id,
                    app.current_position_ref(),
                    update.target,
                ) || !app.live_analysis_enabled
                {
                    return;
                }
                app.active_live_run_id = None;
                app.live_analysis_cancel = None;
                match update.result {
                    Ok(Some(analysis)) => {
                        // The new position has no score yet. Keep the eval already shown
                        // during the search as the animation's starting point.
                        let previous_eval = app.eval_transition_from;
                        app.store_live_analysis(update.target, analysis);
                        app.eval_transition_from = previous_eval;
                        app.eval_transition_id = app.eval_transition_id.wrapping_add(1);
                    }
                    Ok(None) => {}
                    Err(error) => app.live_analysis_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn cancel_live_analysis(&mut self) {
        if let Some(cancelled) = self.live_analysis_cancel.take() {
            cancelled.store(true, Ordering::SeqCst);
        }
        self.active_live_run_id = None;
    }

    fn engine_position(&self, target: PositionRef) -> Option<engine::Position> {
        let starting_fen = self.game.positions.first()?.to_string();
        let moves_uci: Vec<String> = match target {
            PositionRef::Mainline(ply) => self.game.moves[..ply].iter().map(uci_move).collect(),
            PositionRef::Variation(id) => {
                let (base_ply, variation_moves) = self.variations.path_from_mainline(id)?;
                let mut moves: Vec<String> =
                    self.game.moves[..base_ply].iter().map(uci_move).collect();
                moves.extend(variation_moves.iter().map(uci_move));
                moves
            }
        };
        Some(engine::Position {
            board: self.current_board(),
            starting_fen,
            moves_uci,
        })
    }

    fn store_live_analysis(&mut self, target: PositionRef, analysis: engine::Analysis) {
        match target {
            PositionRef::Mainline(ply) => {
                if let Some(slot) = self.analysis.get_mut(ply) {
                    *slot = Some(analysis);
                }
            }
            PositionRef::Variation(id) => self.variations.set_analysis(id, analysis),
        }
    }

    pub(super) fn cancel_analysis(&mut self, cx: &mut Context<Self>) {
        if self.active_analysis_run_id.is_none() {
            return;
        }
        if let Some(cancelled) = self.analysis_cancel.take() {
            cancelled.store(true, Ordering::SeqCst);
        }
        self.active_analysis_run_id = None;
        self.analysis_progress = None;
        self.analysis_error = Some("Analysis cancelled.".into());
        self.has_game_analysis = false;
        self.notice = "Analysis cancelled.".into();
        self.notice_is_error = false;
        cx.notify();
    }

    pub(super) fn invalidate_analysis_run(&mut self) {
        if let Some(cancelled) = self.analysis_cancel.take() {
            cancelled.store(true, Ordering::SeqCst);
        }
        self.active_analysis_run_id = None;
        self.analysis_progress = None;
        self.cancel_live_analysis();
    }

    pub(super) fn set_search_limit(&mut self, limit: engine::SearchLimit, cx: &mut Context<Self>) {
        if self.search_limit == limit {
            return;
        }
        let previous_eval = self.eval_at(self.current_ply);
        let previous_eval_label = self.current_eval_label();
        self.invalidate_analysis_run();
        self.search_limit = limit;
        self.analysis = vec![None; self.game.positions.len()];
        self.has_game_analysis = false;
        self.accuracy = None;
        self.accuracy_depth = None;
        self.variations.clear_analysis();
        self.eval_transition_from = previous_eval;
        self.eval_transition_label = previous_eval_label;
        if self.live_analysis_enabled {
            self.start_live_analysis(cx);
        }
        self.analysis_error = None;
        self.eval_transition_id = self.eval_transition_id.wrapping_add(1);
        self.notice = format!("Search limit set to {}", limit.label());
        self.notice_is_error = false;
        cx.notify();
    }

    pub(super) fn adjust_search_limit(&mut self, delta: i8, cx: &mut Context<Self>) {
        let limit = match self.search_limit {
            engine::SearchLimit::MoveTime(ms) => engine::SearchLimit::MoveTime(
                (ms as i32 + delta as i32 * 100).clamp(100, 5000) as u32,
            ),
            engine::SearchLimit::Depth(depth) => {
                engine::SearchLimit::Depth((depth as i16 + delta as i16).clamp(4, 24) as u8)
            }
        };
        self.set_search_limit(limit, cx);
    }
}

pub(super) fn game_cache_key(game: &Game) -> String {
    let mut key = format!("{}|", game.positions[0]);
    for mv in &game.moves {
        key.push_str(&uci_move(mv));
        key.push(' ');
    }
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in key.bytes() {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

pub(super) fn calculate_game_accuracy(
    game: &Game,
    results: &[engine::Analysis],
) -> Option<crate::accuracy::GameAccuracy> {
    let book = crate::book::review_game(game);
    crate::accuracy::calculate_game_accuracy(&game.positions, results, &book.book_moves)
}

fn analysis_cache_path(key: &str) -> Option<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))?;
    Some(
        root.join("ChessTomic")
            .join("analysis")
            .join(format!("{key}.cache")),
    )
}

pub(super) fn save_cached_analysis(key: &str, results: &[engine::Analysis]) {
    let Some(path) = analysis_cache_path(key) else {
        return;
    };
    let Some(parent) = path.parent() else { return };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let mut text = format!("CHESSTOMIC-ANALYSIS-1\n{}\n", results.len());
    for result in results {
        text.push_str(&format!(
            "{}|{}|{}|{}|",
            result.depth,
            result.white_score_cp.map_or("_".into(), |v| v.to_string()),
            result.white_mate_in.map_or("_".into(), |v| v.to_string()),
            match result.terminal {
                Some(engine::TerminalResult::WhiteWins) => "W",
                Some(engine::TerminalResult::BlackWins) => "B",
                Some(engine::TerminalResult::Draw) => "D",
                None => "_",
            }
        ));
        for candidate in &result.candidates {
            text.push_str(&format!(
                "{}~{}~{}~{}~{};",
                candidate.rank,
                candidate
                    .white_score_cp
                    .map_or("_".into(), |v| v.to_string()),
                candidate
                    .white_mate_in
                    .map_or("_".into(), |v| v.to_string()),
                hex_encode(candidate.principal_variation.as_bytes()),
                hex_encode(candidate.best_move.as_bytes())
            ));
        }
        text.push('\n');
    }
    let temporary = path.with_extension("cache.tmp");
    if std::fs::write(&temporary, text).is_ok() {
        let _ = std::fs::rename(temporary, path);
    }
}

pub(super) fn load_cached_analysis(key: &str, expected: usize) -> Option<Vec<engine::Analysis>> {
    let path = analysis_cache_path(key)?;
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    if lines.next()? != "CHESSTOMIC-ANALYSIS-1" || lines.next()?.parse::<usize>().ok()? != expected
    {
        return None;
    }
    let mut results = Vec::with_capacity(expected);
    for line in lines {
        let mut fields = line.splitn(5, '|');
        let depth = fields.next()?.parse().ok()?;
        let score = parse_optional_i32(fields.next()?)?;
        let mate = parse_optional_i32(fields.next()?)?;
        let terminal = match fields.next()? {
            "W" => Some(engine::TerminalResult::WhiteWins),
            "B" => Some(engine::TerminalResult::BlackWins),
            "D" => Some(engine::TerminalResult::Draw),
            "_" => None,
            _ => return None,
        };
        let candidates = fields
            .next()?
            .split(';')
            .filter(|s| !s.is_empty())
            .map(|s| {
                let mut c = s.split('~');
                Some(engine::Candidate {
                    rank: c.next()?.parse().ok()?,
                    white_score_cp: parse_optional_i32(c.next()?)?,
                    white_mate_in: parse_optional_i32(c.next()?)?,
                    principal_variation: String::from_utf8(hex_decode(c.next()?)?).ok()?,
                    best_move: String::from_utf8(hex_decode(c.next()?)?).ok()?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        results.push(engine::Analysis {
            depth,
            candidates,
            white_score_cp: score,
            white_mate_in: mate,
            terminal,
        });
    }
    (results.len() == expected).then_some(results)
}

fn parse_optional_i32(value: &str) -> Option<Option<i32>> {
    if value == "_" {
        Some(None)
    } else {
        value.parse().ok().map(Some)
    }
}
fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

fn accepts_analysis_update(active_run_id: Option<u64>, update_run_id: u64) -> bool {
    active_run_id == Some(update_run_id)
}

fn can_start_analysis(game_loaded: bool, active_run_id: Option<u64>) -> bool {
    game_loaded && active_run_id.is_none()
}

fn accepts_live_analysis_update(
    active_run_id: Option<u64>,
    update_run_id: u64,
    current_target: PositionRef,
    update_target: PositionRef,
) -> bool {
    active_run_id == Some(update_run_id) && current_target == update_target
}

pub(super) fn analysis_positions(game: &Game) -> Vec<engine::Position> {
    let starting_fen = game.positions[0].to_string();
    (0..game.positions.len())
        .map(|ply| engine::Position {
            board: game.positions[ply],
            starting_fen: starting_fen.clone(),
            moves_uci: game.moves[..ply].iter().map(uci_move).collect(),
        })
        .collect()
}

pub(super) fn find_stockfish() -> Option<PathBuf> {
    let provided_path = PathBuf::from(
        r"D:\stockfish-windows-x86-64-avx2\stockfish\stockfish-windows-x86-64-avx2.exe",
    );
    if provided_path.is_file() {
        return Some(provided_path);
    }

    let path_variable = std::env::var_os("PATH")?;
    std::env::split_paths(&path_variable)
        .map(|directory| directory.join("stockfish.exe"))
        .find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::{accepts_analysis_update, accepts_live_analysis_update, can_start_analysis};
    use crate::variations::PositionRef;

    #[test]
    fn rapid_analysis_clicks_are_rejected_while_a_run_is_active() {
        assert!(can_start_analysis(true, None));
        assert!(!can_start_analysis(true, Some(8)));
        assert!(!can_start_analysis(false, None));
    }

    #[test]
    fn live_results_for_earlier_positions_are_rejected() {
        assert!(accepts_live_analysis_update(
            Some(7),
            7,
            PositionRef::Mainline(4),
            PositionRef::Mainline(4)
        ));
        assert!(!accepts_live_analysis_update(
            Some(8),
            7,
            PositionRef::Mainline(5),
            PositionRef::Mainline(4)
        ));
    }

    #[test]
    fn outdated_analysis_run_results_are_rejected() {
        assert!(accepts_analysis_update(Some(8), 8));
        assert!(!accepts_analysis_update(Some(9), 8));
        assert!(!accepts_analysis_update(None, 8));
    }
}
