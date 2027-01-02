use super::{
    AppPage, ReviewApp, analysis, board::piece_token, move_label_icon, theme,
};
use crate::{
    accuracy::GameAccuracy,
    chess_com::{self, DashboardPayload, DashboardSettings, PlayerProfile, RecentGame},
    engine,
    game::Game,
    move_labels::{self, MoveLabel},
};
use chess::{Color, Piece};
use gpui::{
    Context, Image, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, canvas, div, img, px, relative, rgb,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GraphMode {
    Evaluation,
    WinProbability,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TimeFilter {
    All,
    Bullet,
    Blitz,
    Rapid,
    Daily,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ColorFilter {
    All,
    White,
    Black,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResultFilter {
    All,
    Win,
    Loss,
    Draw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AnalyzedFilter {
    All,
    Analyzed,
    Unanalyzed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputMode {
    /// Initial setup when no home username is saved yet, or explicit "Change my username".
    SetHome,
    /// Temporary lookup of another player (never overwrites `home_username` or `saved_games.json`).
    SwitchPlayer,
}

#[derive(Clone, Debug, Default)]
pub(super) struct PlayerErrorCounts {
    pub inaccuracies: usize,
    pub mistakes: usize,
    pub blunders: usize,
}

#[derive(Clone, Debug)]
pub(super) struct DashboardGameAnalysis {
    pub results: Vec<Option<engine::Analysis>>,
    pub marks: Vec<(usize, Option<u32>)>,
    pub progress: Option<(usize, usize)>,
    pub completed: bool,
    pub error: Option<String>,
    pub accuracy: Option<GameAccuracy>,
    pub white_counts: PlayerErrorCounts,
    pub black_counts: PlayerErrorCounts,
}

impl DashboardGameAnalysis {
    fn from_completed(game: &Game, results: Vec<engine::Analysis>) -> Self {
        let opt_results: Vec<Option<engine::Analysis>> =
            results.iter().cloned().map(Some).collect();
        let accuracy = analysis::calculate_game_accuracy(game, &results);
        let (white_counts, black_counts) = count_errors(game, &opt_results);
        let marks = collect_error_marks(game, &opt_results);
        Self {
            results: opt_results,
            marks,
            progress: None,
            completed: true,
            error: None,
            accuracy,
            white_counts,
            black_counts,
        }
    }
}

pub(super) struct DashboardState {
    pub settings: DashboardSettings,
    pub username_input: String,
    pub input_focused: bool,
    input_open: bool,
    input_mode: InputMode,
    pub loading: bool,
    pub fetch_run_id: u64,
    pub error: Option<String>,
    pub profile: Option<PlayerProfile>,
    pub avatar: Option<Arc<Image>>,
    /// Username whose games are currently displayed (lowercased slug for matching).
    pub viewed_username: Option<String>,
    /// Games fetched in memory for the currently viewed player (never saved when viewing another player).
    pub fetched_games: Vec<RecentGame>,
    /// Locally persisted games (always kept on disk, filtered to `home_username` when viewing own games).
    pub saved_games: Vec<RecentGame>,
    pub selected_game_id: Option<String>,
    pub graph_mode: GraphMode,
    pub hovered_graph_ply: Option<usize>,
    pub analyses: HashMap<String, DashboardGameAnalysis>,
    pub status_notice: Option<String>,

    // Filters on the merged game list
    pub time_filter: TimeFilter,
    pub color_filter: ColorFilter,
    pub result_filter: ResultFilter,
    pub analyzed_filter: AnalyzedFilter,

    // Single sequential Stockfish engine queue (shared by single-game Analyze and Analyze all)
    pub engine_queue: VecDeque<String>,
    pub active_engine_game_id: Option<String>,
    pub batch_total: usize,
    pub batch_done: usize,
    pub batch_failed: usize,
    pub batch_cancel: Option<Arc<AtomicBool>>,
    pub engine_run_id: u64,
}

impl Default for DashboardState {
    fn default() -> Self {
        let settings = chess_com::load_dashboard_settings();
        let saved_games = chess_com::load_saved_games();
        let home_lower = settings
            .home_username
            .as_deref()
            .map(|s| s.to_ascii_lowercase());
        let input_open = home_lower.is_none();
        let selected_game_id = match &home_lower {
            Some(user) => saved_games
                .iter()
                .find(|g| g.belongs_to_player(user))
                .map(|g| g.id.clone()),
            None => None,
        };
        Self {
            username_input: String::new(),
            input_focused: false,
            input_open,
            input_mode: InputMode::SetHome,
            loading: false,
            fetch_run_id: 0,
            error: None,
            profile: None,
            avatar: None,
            viewed_username: home_lower,
            fetched_games: Vec::new(),
            saved_games,
            selected_game_id,
            graph_mode: GraphMode::Evaluation,
            hovered_graph_ply: None,
            analyses: HashMap::new(),
            status_notice: None,
            time_filter: TimeFilter::All,
            color_filter: ColorFilter::All,
            result_filter: ResultFilter::All,
            analyzed_filter: AnalyzedFilter::All,
            engine_queue: VecDeque::new(),
            active_engine_game_id: None,
            batch_total: 0,
            batch_done: 0,
            batch_failed: 0,
            batch_cancel: None,
            engine_run_id: 0,
            settings,
        }
    }
}

impl DashboardState {
    pub(super) fn is_engine_busy(&self) -> bool {
        self.active_engine_game_id.is_some()
    }

    pub(super) fn is_viewing_own_games(&self) -> bool {
        match (&self.settings.home_username, &self.viewed_username) {
            (Some(home), Some(viewed)) => home.eq_ignore_ascii_case(viewed),
            (Some(_), None) => true,
            _ => false,
        }
    }

    /// Returns the deduplicated, newest-first list of games for the currently viewed player.
    /// - When viewing your own games: merges `fetched_games` + `saved_games` matching `home_username`
    ///   (hiding other players' games from `saved_games.json` without deleting them).
    /// - When viewing another player: returns `fetched_games` only (in memory, never persisted).
    pub(super) fn merged_games(&self) -> Vec<&RecentGame> {
        let mut seen = HashSet::<&str>::new();
        let mut out: Vec<&RecentGame> = Vec::new();
        let target_user = self
            .viewed_username
            .as_deref()
            .or(self.settings.home_username.as_deref());

        if self.is_viewing_own_games() {
            for g in self.fetched_games.iter().chain(self.saved_games.iter()) {
                if let Some(user) = target_user {
                    if !g.belongs_to_player(user) {
                        continue;
                    }
                }
                if seen.insert(g.id.as_str()) {
                    out.push(g);
                }
            }
        } else {
            for g in &self.fetched_games {
                if seen.insert(g.id.as_str()) {
                    out.push(g);
                }
            }
        }

        out.sort_by(|a, b| match (a.end_time, b.end_time) {
            (Some(ta), Some(tb)) => tb.cmp(&ta),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        });
        out
    }

    fn filtered_games(&self) -> Vec<&RecentGame> {
        let viewer = self
            .viewed_username
            .as_deref()
            .or(self.settings.home_username.as_deref())
            .unwrap_or("");
        self.merged_games()
            .into_iter()
            .filter(|g| {
                let tc_ok = match self.time_filter {
                    TimeFilter::All => true,
                    TimeFilter::Bullet => g.time_class.eq_ignore_ascii_case("bullet"),
                    TimeFilter::Blitz => g.time_class.eq_ignore_ascii_case("blitz"),
                    TimeFilter::Rapid => g.time_class.eq_ignore_ascii_case("rapid"),
                    TimeFilter::Daily => g.time_class.eq_ignore_ascii_case("daily"),
                };
                if !tc_ok {
                    return false;
                }
                let color_ok = match self.color_filter {
                    ColorFilter::All => true,
                    ColorFilter::White => g.color_for_player(viewer) == Some(Color::White),
                    ColorFilter::Black => g.color_for_player(viewer) == Some(Color::Black),
                };
                if !color_ok {
                    return false;
                }
                let res = g.result_for_player(viewer);
                let result_ok = match self.result_filter {
                    ResultFilter::All => true,
                    ResultFilter::Win => res == "Win",
                    ResultFilter::Loss => res == "Loss",
                    ResultFilter::Draw => res == "Draw",
                };
                if !result_ok {
                    return false;
                }
                let analyzed = self
                    .analyses
                    .get(&g.id)
                    .is_some_and(|st| st.completed);
                match self.analyzed_filter {
                    AnalyzedFilter::All => true,
                    AnalyzedFilter::Analyzed => analyzed,
                    AnalyzedFilter::Unanalyzed => !analyzed,
                }
            })
            .collect()
    }
}

enum DashboardEngineUpdate {
    Progress {
        run_id: u64,
        game_id: String,
        position_index: usize,
        done: usize,
        total: usize,
        analysis: engine::Analysis,
    },
    Finished {
        run_id: u64,
        game_id: String,
        cache_key: String,
        parsed: Game,
        result: Result<Option<Vec<engine::Analysis>>, String>,
    },
}

impl ReviewApp {
    pub(super) fn is_dashboard_engine_busy(&self) -> bool {
        self.dashboard.is_engine_busy()
    }

    pub(super) fn auto_fetch_home_profile(&mut self, cx: &mut Context<Self>) {
        if let Some(home) = self.dashboard.settings.home_username.clone() {
            self.fetch_player(&home, true, cx);
        }
    }

    pub(super) fn handle_dashboard_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.dashboard.input_focused || !self.dashboard.input_open {
            return false;
        }
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if (mods.control || mods.platform) && key.eq_ignore_ascii_case("v") {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                let cleaned: String = text
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                    .take(50)
                    .collect();
                self.dashboard.username_input.push_str(&cleaned);
                if self.dashboard.username_input.len() > 50 {
                    self.dashboard.username_input.truncate(50);
                }
                cx.notify();
            }
            return true;
        }
        if (mods.control || mods.platform) && key.eq_ignore_ascii_case("a") {
            self.dashboard.username_input.clear();
            cx.notify();
            return true;
        }
        match key {
            "enter" => {
                self.submit_dashboard_username(cx);
                true
            }
            "backspace" => {
                self.dashboard.username_input.pop();
                cx.notify();
                true
            }
            "escape" => {
                self.dashboard.input_focused = false;
                if self.dashboard.settings.home_username.is_some() {
                    self.dashboard.input_open = false;
                }
                cx.notify();
                true
            }
            _ => {
                if let Some(ch) = event.keystroke.key_char.as_deref() {
                    if !mods.control && !mods.alt && !mods.platform {
                        let valid: String = ch
                            .chars()
                            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                            .collect();
                        if !valid.is_empty() && self.dashboard.username_input.len() < 50 {
                            self.dashboard.username_input.push_str(&valid);
                            cx.notify();
                        }
                        return true;
                    }
                } else if key.len() == 1 && !mods.control && !mods.alt && !mods.platform {
                    let ch = key.chars().next().unwrap();
                    if (ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
                        && self.dashboard.username_input.len() < 50
                    {
                        self.dashboard.username_input.push(ch);
                        cx.notify();
                    }
                    return true;
                }
                false
            }
        }
    }

    fn find_dashboard_game(&self, game_id: &str) -> Option<&RecentGame> {
        self.dashboard
            .fetched_games
            .iter()
            .find(|g| g.id == game_id)
            .or_else(|| self.dashboard.saved_games.iter().find(|g| g.id == game_id))
    }

    pub(super) fn refresh_dashboard_cached_analyses(&mut self) {
        let all_games: Vec<RecentGame> = self
            .dashboard
            .fetched_games
            .iter()
            .chain(self.dashboard.saved_games.iter())
            .cloned()
            .collect();
        for g in &all_games {
            if self
                .dashboard
                .analyses
                .get(&g.id)
                .is_some_and(|st| st.completed)
            {
                continue;
            }
            if !g.is_supported() {
                continue;
            }
            let Some(pgn) = g.pgn.as_deref() else {
                continue;
            };
            if let Ok(parsed) = Game::parse_pgn(pgn) {
                let key = analysis::game_cache_key(&parsed);
                if let Some(cached) = analysis::load_cached_analysis(&key, parsed.positions.len()) {
                    self.dashboard.analyses.insert(
                        g.id.clone(),
                        DashboardGameAnalysis::from_completed(&parsed, cached),
                    );
                }
            }
        }
    }

    pub(super) fn remove_saved_game(&mut self, game_id: &str, cx: &mut Context<Self>) {
        let removed_saved = {
            let before = self.dashboard.saved_games.len();
            self.dashboard.saved_games.retain(|g| g.id != game_id);
            self.dashboard.saved_games.len() != before
        };
        let before_fetched = self.dashboard.fetched_games.len();
        self.dashboard.fetched_games.retain(|g| g.id != game_id);
        let removed_fetched = self.dashboard.fetched_games.len() != before_fetched;
        if removed_saved {
            chess_com::save_games(&self.dashboard.saved_games);
        }
        if removed_saved || removed_fetched {
            if self.dashboard.selected_game_id.as_deref() == Some(game_id) {
                self.dashboard.selected_game_id = self
                    .dashboard
                    .merged_games()
                    .first()
                    .map(|g| g.id.clone());
            }
            cx.notify();
        }
    }

    pub(super) fn clear_saved_games(&mut self, cx: &mut Context<Self>) {
        if self.dashboard.saved_games.is_empty() && self.dashboard.fetched_games.is_empty() {
            return;
        }
        if self.dashboard.is_viewing_own_games() {
            self.dashboard.saved_games.clear();
            self.dashboard.fetched_games.clear();
            chess_com::save_games(&self.dashboard.saved_games);
            self.dashboard.selected_game_id = None;
            self.dashboard.status_notice = Some("Cleared saved games.".into());
            cx.notify();
        }
    }

    fn submit_dashboard_username(&mut self, cx: &mut Context<Self>) {
        let raw = self.dashboard.username_input.clone();
        let set_as_home = self.dashboard.input_mode == InputMode::SetHome
            || self.dashboard.settings.home_username.is_none();
        self.fetch_player(&raw, set_as_home, cx);
    }

    fn fetch_player(&mut self, raw: &str, set_as_home: bool, cx: &mut Context<Self>) {
        let slug = match chess_com::validate_username(raw) {
            Ok(s) => s,
            Err(err) => {
                self.dashboard.error = Some(err.to_string());
                self.dashboard.loading = false;
                cx.notify();
                return;
            }
        };
        let raw_owned = raw.to_string();
        self.dashboard.status_notice = None;
        self.dashboard.loading = true;
        self.dashboard.error = None;
        self.dashboard.fetch_run_id = self.dashboard.fetch_run_id.wrapping_add(1);
        let run_id = self.dashboard.fetch_run_id;

        let (sender, receiver) =
            async_channel::bounded::<Result<DashboardPayload, chess_com::FetchError>>(1);
        std::thread::spawn(move || {
            let result = chess_com::fetch_player_dashboard(&raw_owned);
            let _ = sender.send_blocking(result);
        });

        cx.spawn(async move |this, cx| {
            let Ok(result) = receiver.recv().await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if app.dashboard.fetch_run_id != run_id {
                    return;
                }
                app.dashboard.loading = false;
                match result {
                    Ok(payload) => {
                        app.dashboard.avatar = payload.avatar_bytes.map(|bytes| {
                            let format = chess_com::detect_image_format(&bytes);
                            Arc::new(Image::from_bytes(format, bytes))
                        });
                        let canonical = payload.profile.username.clone();
                        let should_save_home =
                            set_as_home || app.dashboard.settings.home_username.is_none();
                        if should_save_home {
                            app.dashboard.settings.home_username = Some(canonical.clone());
                            chess_com::save_dashboard_settings(&app.dashboard.settings);
                        }
                        app.dashboard.viewed_username = Some(canonical.to_ascii_lowercase());
                        app.dashboard.profile = Some(payload.profile);
                        app.dashboard.username_input.clear();
                        app.dashboard.input_focused = false;
                        app.dashboard.input_open = false;

                        let is_own = app.dashboard.is_viewing_own_games();
                        if is_own {
                            let (added, updated) = chess_com::merge_saved_games(
                                &mut app.dashboard.saved_games,
                                &payload.games,
                            );
                            if added > 0 || updated {
                                chess_com::save_games(&app.dashboard.saved_games);
                            }
                            if added > 0 {
                                app.dashboard.status_notice = Some(format!(
                                    "Saved {added} new {} for {canonical}.",
                                    if added == 1 { "game" } else { "games" }
                                ));
                            }
                        } else {
                            app.dashboard.status_notice = Some(format!(
                                "Viewing {canonical} (not saved to your games)."
                            ));
                        }
                        app.dashboard.fetched_games = payload.games;
                        app.dashboard.selected_game_id = app
                            .dashboard
                            .merged_games()
                            .first()
                            .map(|g| g.id.clone());
                        app.dashboard.error = None;
                        app.refresh_dashboard_cached_analyses();
                    }
                    Err(err) => {
                        app.dashboard.error = Some(format!("{err} ({slug})"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn back_to_my_games(&mut self, cx: &mut Context<Self>) {
        self.dashboard.input_open = false;
        self.dashboard.input_focused = false;
        if let Some(home) = self.dashboard.settings.home_username.clone() {
            self.fetch_player(&home, true, cx);
        }
    }

    fn open_switch_player(&mut self, mode: InputMode, cx: &mut Context<Self>) {
        self.dashboard.input_mode = mode;
        self.dashboard.input_open = true;
        self.dashboard.input_focused = true;
        self.dashboard.username_input.clear();
        self.dashboard.error = None;
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Single-job sequential Stockfish queue (inline single Analyze & Analyze all)
    // -----------------------------------------------------------------------
    pub(super) fn analyze_dashboard_game(&mut self, game_id: String, cx: &mut Context<Self>) {
        let Some(recent) = self.find_dashboard_game(&game_id).cloned() else {
            return;
        };
        self.dashboard.selected_game_id = Some(game_id.clone());
        self.dashboard.status_notice = None;

        if let Some(reason) = recent.unsupported_reason() {
            self.dashboard.analyses.insert(
                game_id,
                DashboardGameAnalysis {
                    results: Vec::new(),
                    marks: Vec::new(),
                    progress: None,
                    completed: false,
                    error: Some(reason),
                    accuracy: None,
                    white_counts: PlayerErrorCounts::default(),
                    black_counts: PlayerErrorCounts::default(),
                },
            );
            cx.notify();
            return;
        }
        // Serve straight from disk cache if already analyzed.
        if let Some(pgn) = recent.pgn.as_deref() {
            if let Ok(parsed) = Game::parse_pgn(pgn) {
                let key = analysis::game_cache_key(&parsed);
                if let Some(cached) = analysis::load_cached_analysis(&key, parsed.positions.len()) {
                    self.dashboard.analyses.insert(
                        game_id,
                        DashboardGameAnalysis::from_completed(&parsed, cached),
                    );
                    cx.notify();
                    return;
                }
            }
        }
        if self.analysis_progress.is_some() {
            self.dashboard.error =
                Some("Wait for or cancel the Analysis page run before analyzing here.".into());
            cx.notify();
            return;
        }
        if self.dashboard.active_engine_game_id.as_deref() == Some(game_id.as_str())
            || self.dashboard.engine_queue.iter().any(|id| id == &game_id)
        {
            return;
        }
        if self.dashboard.is_engine_busy() {
            self.dashboard.engine_queue.push_back(game_id);
            self.dashboard.batch_total += 1;
            cx.notify();
            return;
        }
        self.dashboard.engine_queue.clear();
        self.dashboard.engine_queue.push_back(game_id);
        self.dashboard.batch_total = 1;
        self.dashboard.batch_done = 0;
        self.dashboard.batch_failed = 0;
        self.start_next_dashboard_engine_job(cx);
    }

    pub(super) fn analyze_all_dashboard_games(&mut self, cx: &mut Context<Self>) {
        if self.analysis_progress.is_some() {
            self.dashboard.error =
                Some("Wait for or cancel the Analysis page run before running Analyze all.".into());
            cx.notify();
            return;
        }
        if self.dashboard.is_engine_busy() {
            return;
        }
        if self.engine_path.is_none() {
            self.dashboard.error = Some("Stockfish not found. Choose an engine in Analysis.".into());
            cx.notify();
            return;
        }
        let ids: Vec<String> = self
            .dashboard
            .merged_games()
            .into_iter()
            .filter(|g| {
                g.is_supported()
                    && !self
                        .dashboard
                        .analyses
                        .get(&g.id)
                        .is_some_and(|st| st.completed)
            })
            .map(|g| g.id.clone())
            .collect();
        if ids.is_empty() {
            self.dashboard.status_notice = Some("All supported games are already analyzed.".into());
            cx.notify();
            return;
        }
        self.dashboard.error = None;
        self.dashboard.status_notice = None;
        self.dashboard.engine_queue = ids.into_iter().collect();
        self.dashboard.batch_total = self.dashboard.engine_queue.len();
        self.dashboard.batch_done = 0;
        self.dashboard.batch_failed = 0;
        self.start_next_dashboard_engine_job(cx);
    }

    pub(super) fn cancel_dashboard_engine_batch(&mut self, cx: &mut Context<Self>) {
        self.dashboard.engine_queue.clear();
        if let Some(flag) = self.dashboard.batch_cancel.take() {
            flag.store(true, Ordering::SeqCst);
        }
        self.dashboard.engine_run_id = self.dashboard.engine_run_id.wrapping_add(1);
        if let Some(active_id) = self.dashboard.active_engine_game_id.take() {
            if let Some(st) = self.dashboard.analyses.get_mut(&active_id) {
                st.progress = None;
            }
        }
        self.dashboard.batch_total = 0;
        self.dashboard.batch_done = 0;
        self.dashboard.batch_failed = 0;
        self.dashboard.status_notice = Some("Analysis cancelled.".into());
        cx.notify();
    }

    fn start_next_dashboard_engine_job(&mut self, cx: &mut Context<Self>) {
        let Some(executable) = self.engine_path.clone() else {
            self.dashboard.engine_queue.clear();
            self.dashboard.active_engine_game_id = None;
            self.dashboard.error = Some("Stockfish not found. Choose an engine in Analysis.".into());
            cx.notify();
            return;
        };
        // Stop any idle/background live analysis or opening eval so only ONE Stockfish runs.
        self.cancel_live_analysis();
        self.openings.cancel_engine_jobs();

        while let Some(game_id) = self.dashboard.engine_queue.pop_front() {
            let Some(recent) = self.find_dashboard_game(&game_id).cloned() else {
                self.dashboard.batch_failed += 1;
                continue;
            };
            let Some(pgn) = recent.pgn.as_deref() else {
                self.dashboard.batch_failed += 1;
                self.record_dashboard_game_error(game_id, "No PGN available.".into());
                continue;
            };
            let parsed = match Game::parse_pgn(pgn) {
                Ok(g) => g,
                Err(err) => {
                    self.dashboard.batch_failed += 1;
                    self.record_dashboard_game_error(game_id, err);
                    continue;
                }
            };
            let cache_key = analysis::game_cache_key(&parsed);
            if let Some(cached) = analysis::load_cached_analysis(&cache_key, parsed.positions.len()) {
                self.dashboard.analyses.insert(
                    game_id,
                    DashboardGameAnalysis::from_completed(&parsed, cached),
                );
                self.dashboard.batch_done += 1;
                continue;
            }

            let positions = analysis::analysis_positions(&parsed);
            let total = positions.len();
            let limit = match self.search_limit {
                engine::SearchLimit::Depth(d) => engine::SearchLimit::Depth(d),
                engine::SearchLimit::MoveTime(_) => engine::SearchLimit::Depth(12),
            };
            self.dashboard.engine_run_id = self.dashboard.engine_run_id.wrapping_add(1);
            let run_id = self.dashboard.engine_run_id;
            let cancel = Arc::new(AtomicBool::new(false));
            self.dashboard.batch_cancel = Some(Arc::clone(&cancel));
            self.dashboard.active_engine_game_id = Some(game_id.clone());
            self.dashboard.analyses.insert(
                game_id.clone(),
                DashboardGameAnalysis {
                    results: vec![None; total],
                    marks: Vec::new(),
                    progress: Some((0, total)),
                    completed: false,
                    error: None,
                    accuracy: None,
                    white_counts: PlayerErrorCounts::default(),
                    black_counts: PlayerErrorCounts::default(),
                },
            );

            let (sender, receiver) = async_channel::unbounded();
            let worker_game_id = game_id.clone();
            std::thread::spawn(move || {
                let result = engine::analyze_positions(
                    &executable,
                    &positions,
                    limit,
                    cancel,
                    |position_index, done, total, analysis| {
                        let _ = sender.send_blocking(DashboardEngineUpdate::Progress {
                            run_id,
                            game_id: worker_game_id.clone(),
                            position_index,
                            done,
                            total,
                            analysis: analysis.clone(),
                        });
                    },
                );
                let _ = sender.send_blocking(DashboardEngineUpdate::Finished {
                    run_id,
                    game_id: worker_game_id,
                    cache_key,
                    parsed,
                    result,
                });
            });

            cx.spawn(async move |this, cx| {
                while let Ok(update) = receiver.recv().await {
                    let is_finished = matches!(update, DashboardEngineUpdate::Finished { .. });
                    let _ = this.update(cx, |app, cx| {
                        match update {
                            DashboardEngineUpdate::Progress {
                                run_id: u_run,
                                game_id,
                                position_index,
                                done,
                                total,
                                analysis,
                            } => {
                                if app.dashboard.engine_run_id != u_run {
                                    return;
                                }
                                if let Some(st) = app.dashboard.analyses.get_mut(&game_id) {
                                    st.progress = Some((done, total));
                                    if let Some(slot) = st.results.get_mut(position_index) {
                                        *slot = Some(analysis);
                                    }
                                }
                            }
                            DashboardEngineUpdate::Finished {
                                run_id: u_run,
                                game_id,
                                cache_key,
                                parsed,
                                result,
                            } => {
                                if app.dashboard.engine_run_id != u_run {
                                    return;
                                }
                                app.dashboard.batch_cancel = None;
                                app.dashboard.active_engine_game_id = None;
                                match result {
                                    Ok(Some(results)) => {
                                        analysis::save_cached_analysis(&cache_key, &results);
                                        app.dashboard.analyses.insert(
                                            game_id,
                                            DashboardGameAnalysis::from_completed(&parsed, results),
                                        );
                                        app.dashboard.batch_done += 1;
                                    }
                                    Ok(None) => {
                                        app.record_dashboard_game_error(
                                            game_id,
                                            "Analysis cancelled.".into(),
                                        );
                                        app.dashboard.batch_failed += 1;
                                    }
                                    Err(err) => {
                                        app.record_dashboard_game_error(game_id, err);
                                        app.dashboard.batch_failed += 1;
                                    }
                                }
                                app.start_next_dashboard_engine_job(cx);
                            }
                        }
                        cx.notify();
                    });
                    if is_finished {
                        break;
                    }
                }
            })
            .detach();
            cx.notify();
            return;
        }

        // Queue finished!
        let done = self.dashboard.batch_done;
        let failed = self.dashboard.batch_failed;
        if self.dashboard.batch_total > 0 {
            self.dashboard.status_notice = Some(if failed > 0 {
                format!("Analyzed {done} games ({failed} failed).")
            } else {
                format!("Analyzed {done} {}.", if done == 1 { "game" } else { "games" })
            });
        }
        self.dashboard.active_engine_game_id = None;
        self.dashboard.batch_cancel = None;
        self.dashboard.batch_total = 0;
        self.dashboard.batch_done = 0;
        self.dashboard.batch_failed = 0;
        cx.notify();
    }

    fn record_dashboard_game_error(&mut self, game_id: String, msg: String) {
        self.dashboard.analyses.insert(
            game_id,
            DashboardGameAnalysis {
                results: Vec::new(),
                marks: Vec::new(),
                progress: None,
                completed: false,
                error: Some(msg),
                accuracy: None,
                white_counts: PlayerErrorCounts::default(),
                black_counts: PlayerErrorCounts::default(),
            },
        );
    }

    pub(super) fn view_dashboard_game(&mut self, game_id: &str, cx: &mut Context<Self>) {
        let Some(recent) = self.find_dashboard_game(game_id).cloned() else {
            return;
        };
        let Some(pgn) = recent.pgn.as_deref() else {
            self.dashboard.status_notice = Some("No PGN available for this game.".into());
            cx.notify();
            return;
        };
        if !recent.is_supported() {
            self.dashboard.status_notice = recent.unsupported_reason();
            cx.notify();
            return;
        }
        self.active_page = AppPage::Analysis;
        self.dashboard.input_focused = false;
        self.load_pgn_text(pgn, None, cx);
        self.notice = format!("{} vs {}", recent.white_username, recent.black_username);
        self.notice_is_error = false;
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // View rendering
    // -----------------------------------------------------------------------
    pub(super) fn dashboard_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // Viewport-locked layout so the Game Analysis card stays visible while scrolling the game list.
        div()
            .id("dashboard-page")
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .h_full()
            .px_6()
            .py_4()
            .flex()
            .flex_col()
            .gap_3()
            .on_click(cx.listener(|app, _, _, cx| {
                if app.dashboard.input_focused {
                    app.dashboard.input_focused = false;
                    cx.notify();
                }
            }))
            .child(self.dashboard_profile_strip(cx))
            .child(self.dashboard_player_input_panel(cx))
            .child(self.dashboard_feedback_banner(cx))
            .child(self.dashboard_stat_tiles())
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .items_stretch()
                    .gap_4()
                    .child(self.dashboard_games_section(cx))
                    .child(self.dashboard_analysis_card(cx)),
            )
    }

    /// Single compact profile strip combining title/identity, inline ratings, and player actions.
    fn dashboard_profile_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let viewing_other =
            self.dashboard.settings.home_username.is_some() && !self.dashboard.is_viewing_own_games();

        let left_identity = if let Some(profile) = &self.dashboard.profile {
            let avatar_el = if let Some(avatar) = &self.dashboard.avatar {
                img(Arc::clone(avatar))
                    .w(px(44.0))
                    .h(px(44.0))
                    .rounded_lg()
                    .into_any_element()
            } else {
                let initial = profile
                    .username
                    .chars()
                    .next()
                    .unwrap_or('?')
                    .to_ascii_uppercase()
                    .to_string();
                div()
                    .w(px(44.0))
                    .h(px(44.0))
                    .rounded_lg()
                    .bg(rgb(theme::SAGE_SOFT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(theme::ACCENT))
                    .child(initial)
                    .into_any_element()
            };
            let mut meta_parts: Vec<String> = Vec::new();
            if let Some(name) = profile.name.as_deref().filter(|s| !s.trim().is_empty()) {
                meta_parts.push(name.to_string());
            }
            if let Some(country) = profile.country_name.as_deref().or(profile.country_code.as_deref()) {
                meta_parts.push(country.to_string());
            }
            let meta_line = if viewing_other {
                format!("Viewing another player (not saved) · {}", meta_parts.join(" · "))
            } else if meta_parts.is_empty() {
                "Chess.com profile".to_string()
            } else {
                meta_parts.join(" · ")
            };

            let inline_rating = |label: &'static str, val: Option<u32>| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_xs()
                    .child(
                        div()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(label),
                    )
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(val.map_or_else(|| "—".into(), |r| r.to_string())),
                    )
            };

            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .min_w(px(0.0))
                        .child(avatar_el)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w(px(0.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_lg()
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(rgb(theme::TEXT_PRIMARY))
                                                .child(profile.username.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .w(px(15.0))
                                                .h(px(15.0))
                                                .rounded_full()
                                                .bg(rgb(0x2e8540))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_xs()
                                                .text_color(rgb(0xffffff))
                                                .child("✓"),
                                        ),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(rgb(theme::TEXT_MUTED))
                                        .child(meta_line),
                                ),
                        ),
                )
                .child(div().w(px(1.0)).h(px(28.0)).bg(rgb(theme::CARD_DIVIDER)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_4()
                        .child(inline_rating("Bullet", profile.bullet))
                        .child(inline_rating("Blitz", profile.blitz))
                        .child(inline_rating("Rapid", profile.rapid)),
                )
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(
                    div()
                        .text_xl()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child("Dashboard"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(if self.dashboard.loading {
                            "Loading profile and recent games from Chess.com…"
                        } else {
                            "Connect your Chess.com username to see what to work on."
                        }),
                )
                .into_any_element()
        };

        let mut actions = div().flex_shrink_0().flex().items_center().gap_2();
        if viewing_other {
            actions = actions.child(
                div()
                    .id("dash-back-home-btn")
                    .h(px(32.0))
                    .px_3()
                    .rounded_lg()
                    .bg(rgb(theme::SAGE_SOFT))
                    .border_1()
                    .border_color(rgb(theme::SAGE_SELECTED_BORDER))
                    .hover(|s| s.bg(rgb(0xd4e7d2)))
                    .flex()
                    .items_center()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::ACCENT))
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.back_to_my_games(cx);
                    }))
                    .child("← Back to my games"),
            );
        }
        if self.dashboard.settings.home_username.is_some() {
            actions = actions
                .child(
                    div()
                        .id("dash-switch-player-btn")
                        .h(px(32.0))
                        .px_3()
                        .rounded_lg()
                        .bg(rgb(theme::ROW_ALT))
                        .border_1()
                        .border_color(rgb(theme::CARD_BORDER))
                        .hover(|s| s.bg(rgb(theme::SURFACE_HOVER)))
                        .flex()
                        .items_center()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| {
                            cx.stop_propagation();
                            app.open_switch_player(InputMode::SwitchPlayer, cx);
                        }))
                        .child("Switch player"),
                )
                .child(
                    div()
                        .id("dash-change-home-btn")
                        .h(px(32.0))
                        .px_3()
                        .rounded_lg()
                        .hover(|s| s.bg(rgb(theme::ROW_ALT)))
                        .flex()
                        .items_center()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(theme::TEXT_MUTED))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| {
                            cx.stop_propagation();
                            app.open_switch_player(InputMode::SetHome, cx);
                        }))
                        .child("Change my username"),
                );
        }

        div()
            .flex_shrink_0()
            .w_full()
            .px_4()
            .py(px(10.0))
            .rounded_xl()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .child(left_identity)
            .child(actions)
    }

    /// 4 equal-width stat tiles highlighting key takeaways and sample sizes.
    fn dashboard_stat_tiles(&self) -> impl IntoElement {
        let games = self.dashboard.merged_games();
        let total = games.len();
        let is_own = self.dashboard.is_viewing_own_games();
        let viewer = self
            .dashboard
            .viewed_username
            .as_deref()
            .or(self.dashboard.settings.home_username.as_deref())
            .unwrap_or("");

        let mut wins = 0usize;
        let mut losses = 0usize;
        let mut draws = 0usize;
        let mut analyzed_count = 0usize;
        let mut acc_sum = 0.0f64;
        let mut acc_n = 0usize;
        let mut blunder_sum = 0usize;
        let mut blunder_n = 0usize;
        let mut decided_matches_analyzed = true;

        for g in &games {
            let is_decided = match g.result_for_player(viewer) {
                "Win" => {
                    wins += 1;
                    true
                }
                "Loss" => {
                    losses += 1;
                    true
                }
                "Draw" => {
                    draws += 1;
                    true
                }
                _ => false,
            };
            let is_analyzed = if let Some(st) = self
                .dashboard
                .analyses
                .get(&g.id)
                .filter(|s| s.completed)
            {
                analyzed_count += 1;
                let side = g.color_for_player(viewer);
                if let (Some(acc), Some(c)) = (st.accuracy, side) {
                    acc_sum += if c == Color::White { acc.white } else { acc.black };
                    acc_n += 1;
                }
                if let Some(c) = side {
                    blunder_sum += if c == Color::White {
                        st.white_counts.blunders
                    } else {
                        st.black_counts.blunders
                    };
                    blunder_n += 1;
                }
                true
            } else {
                false
            };
            if is_decided != is_analyzed {
                decided_matches_analyzed = false;
            }
        }

        let avg_acc_val = if acc_n > 0 {
            format!("{:.1}%", acc_sum / acc_n as f64)
        } else {
            "—".into()
        };
        let avg_acc_sub = if acc_n == 0 {
            "Analyze games to measure".into()
        } else if acc_n != analyzed_count {
            format!("Our estimate · from {acc_n} analyzed {}", games_word(acc_n))
        } else {
            "Our estimate".into()
        };

        let decided = wins + losses + draws;
        let win_rate_val = if decided > 0 {
            format!("{}%", ((wins as f32 / decided as f32) * 100.0).round() as usize)
        } else {
            "—".into()
        };
        let win_rate_sub = if decided == 0 {
            "No completed games yet".into()
        } else if !decided_matches_analyzed || analyzed_count == 0 {
            format!(
                "{wins}W · {losses}L · {draws}D · from {decided} completed {}",
                games_word(decided)
            )
        } else {
            format!("{wins}W · {losses}L · {draws}D")
        };

        let blunder_val = if blunder_n > 0 {
            format!("{:.1}", blunder_sum as f32 / blunder_n as f32)
        } else {
            "—".into()
        };
        let blunder_sub = if blunder_n == 0 {
            "Analyze games to measure".into()
        } else if blunder_n != analyzed_count {
            format!(
                "{blunder_sum} total · from {blunder_n} analyzed {}",
                games_word(blunder_n)
            )
        } else {
            format!("{blunder_sum} total")
        };

        let unanalyzed = games
            .iter()
            .filter(|g| {
                g.is_supported()
                    && !self
                        .dashboard
                        .analyses
                        .get(&g.id)
                        .is_some_and(|s| s.completed)
            })
            .count();
        let analyzed_val = if total > 0 {
            format!("{analyzed_count} / {total}")
        } else {
            "—".into()
        };
        let analyzed_sub = if total == 0 {
            "No games loaded".into()
        } else if unanalyzed > 0 {
            format!("{unanalyzed} unanalyzed")
        } else {
            "All supported games done".into()
        };

        let sample_caption = stat_sample_caption(analyzed_count, total, is_own, viewer);

        let tile = |label: &'static str, value: String, sub: String| {
            div()
                .flex_1()
                .min_w(px(150.0))
                .px_4()
                .py(px(10.0))
                .rounded_xl()
                .bg(rgb(theme::CARD_BG))
                .border_1()
                .border_color(rgb(theme::CARD_BORDER))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(label),
                )
                .child(
                    div()
                        .text_xl()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child(value),
                )
                .child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(sub),
                )
        };

        let mut wrapper = div()
            .flex_shrink_0()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0));
        if let Some(caption) = sample_caption {
            wrapper = wrapper.child(
                div()
                    .px_1()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(caption),
            );
        }
        wrapper.child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap_3()
                .child(tile("Avg Accuracy", avg_acc_val, avg_acc_sub))
                .child(tile("Win Rate", win_rate_val, win_rate_sub))
                .child(tile("Blunders / Game", blunder_val, blunder_sub))
                .child(tile("Analyzed", analyzed_val, analyzed_sub)),
        )
    }

    fn dashboard_player_input_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.dashboard.input_open {
            return div().into_any_element();
        }
        let is_set_home = self.dashboard.input_mode == InputMode::SetHome
            || self.dashboard.settings.home_username.is_none();
        let label = if is_set_home {
            "Your Chess.com username (saved automatically)"
        } else {
            "Look up another player (does not change your saved username)"
        };
        let btn_text = if self.dashboard.loading {
            "Fetching…"
        } else if is_set_home {
            "Save & Fetch"
        } else {
            "Look up"
        };
        let input_border = if self.dashboard.input_focused {
            theme::ACCENT
        } else {
            theme::CARD_BORDER
        };
        let has_text = !self.dashboard.username_input.is_empty();
        let display_text = if has_text {
            self.dashboard.username_input.clone()
        } else {
            "Enter Chess.com username…".to_string()
        };
        let loading = self.dashboard.loading;

        let mut fetch_btn = div()
            .id("fetch-chesscom-btn")
            .flex_shrink_0()
            .px_4()
            .py(px(8.0))
            .rounded_lg()
            .bg(rgb(if loading {
                theme::SURFACE_MUTED
            } else {
                theme::ACCENT
            }))
            .text_color(rgb(if loading {
                theme::TEXT_SECONDARY
            } else {
                theme::ACCENT_TEXT
            }))
            .text_xs()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(btn_text);
        if !loading {
            fetch_btn = fetch_btn
                .hover(|s| s.bg(rgb(theme::ACCENT_HOVER)))
                .cursor_pointer()
                .on_click(cx.listener(|app, _, _, cx| {
                    cx.stop_propagation();
                    app.submit_dashboard_username(cx);
                }));
        }

        let mut row = div()
            .id("chesscom-username-input")
            .w_full()
            .max_w(px(640.0))
            .px_3()
            .py(px(7.0))
            .rounded_xl()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(input_border))
            .flex()
            .items_center()
            .gap_3()
            .cursor_text()
            .on_click(cx.listener(|app, _, _, cx| {
                app.dashboard.input_focused = true;
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(34.0))
                    .h(px(34.0))
                    .rounded_full()
                    .bg(rgb(theme::SAGE_SOFT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(piece_token(Piece::Pawn, Color::White, 20.0)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(label),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(if has_text {
                                gpui::FontWeight::BOLD
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(rgb(if has_text {
                                theme::TEXT_PRIMARY
                            } else {
                                theme::TEXT_MUTED
                            }))
                            .child(if self.dashboard.input_focused {
                                format!(
                                    "{}|",
                                    if has_text {
                                        &self.dashboard.username_input
                                    } else {
                                        ""
                                    }
                                )
                            } else {
                                display_text
                            }),
                    ),
            );

        if has_text {
            row = row.child(
                div()
                    .id("clear-username-btn")
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .text_sm()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .hover(|s| s.bg(rgb(theme::SURFACE_MUTED)))
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.dashboard.username_input.clear();
                        app.dashboard.input_focused = true;
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child("×"),
            );
        }
        row = row.child(fetch_btn);
        if self.dashboard.settings.home_username.is_some() {
            row = row.child(
                div()
                    .id("close-username-panel-btn")
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .hover(|s| s.bg(rgb(theme::SURFACE_MUTED)))
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.dashboard.input_open = false;
                        app.dashboard.input_focused = false;
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child("Cancel"),
            );
        }
        row.into_any_element()
    }

    fn dashboard_feedback_banner(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(err) = &self.dashboard.error {
            return div()
                .w_full()
                .pl_3()
                .pr_1()
                .py_1()
                .min_h(px(36.0))
                .rounded_lg()
                .bg(rgb(theme::ERROR_BG))
                .border_1()
                .border_color(rgb(0xe0b7b0))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_xs()
                .text_color(rgb(theme::ERROR_TEXT))
                .child(div().flex_1().min_w(px(0.0)).child(err.clone()))
                .child(
                    div()
                        .id("dash-dismiss-error")
                        .flex_shrink_0()
                        .w(px(32.0))
                        .h(px(32.0))
                        .rounded_md()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_sm()
                        .text_color(rgb(theme::ERROR_TEXT))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(0xebd0c8)))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.dashboard.error = None;
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .child("×"),
                )
                .into_any_element();
        }
        if let Some(notice) = &self.dashboard.status_notice {
            return div()
                .w_full()
                .pl_3()
                .pr_1()
                .py_1()
                .min_h(px(36.0))
                .rounded_lg()
                .bg(rgb(theme::NOTICE_BG))
                .border_1()
                .border_color(rgb(0xc6dcc6))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_xs()
                .text_color(rgb(theme::NOTICE_TEXT))
                .child(div().flex_1().min_w(px(0.0)).child(notice.clone()))
                .child(
                    div()
                        .id("dash-dismiss-notice")
                        .flex_shrink_0()
                        .w(px(32.0))
                        .h(px(32.0))
                        .rounded_md()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_sm()
                        .text_color(rgb(theme::NOTICE_TEXT))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(0xcce2cc)))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.dashboard.status_notice = None;
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .child("×"),
                )
                .into_any_element();
        }
        div().into_any_element()
    }

    fn dashboard_games_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let is_own = self.dashboard.is_viewing_own_games();
        let viewer = self
            .dashboard
            .viewed_username
            .as_deref()
            .or(self.dashboard.settings.home_username.as_deref())
            .unwrap_or("");
        let merged_count = self.dashboard.merged_games().len();
        let filtered = self.dashboard.filtered_games();
        let unanalyzed_supported_count = self
            .dashboard
            .merged_games()
            .into_iter()
            .filter(|g| {
                g.is_supported()
                    && !self
                        .dashboard
                        .analyses
                        .get(&g.id)
                        .is_some_and(|s| s.completed)
            })
            .count();

        // Batch action bar: Analyze all or live progress + Cancel
        let batch_busy = self.dashboard.is_engine_busy();
        let batch_controls = if batch_busy {
            let active_progress = self
                .dashboard
                .active_engine_game_id
                .as_ref()
                .and_then(|id| self.dashboard.analyses.get(id))
                .and_then(|s| s.progress)
                .map(|(d, t)| format!(" · {d}/{t} pos"))
                .unwrap_or_default();
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::ACCENT))
                        .child(format!(
                            "Analyzing {}/{} games{active_progress}",
                            self.dashboard.batch_done + 1,
                            self.dashboard.batch_total.max(1)
                        )),
                )
                .child(
                    div()
                        .id("dash-batch-cancel")
                        .px_3()
                        .py(px(5.0))
                        .rounded_md()
                        .bg(rgb(theme::ERROR_BG))
                        .hover(|s| s.bg(rgb(0xefd0ca)))
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::ERROR_TEXT))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.cancel_dashboard_engine_batch(cx);
                        }))
                        .child("Cancel"),
                )
                .into_any_element()
        } else {
            let mut row = div().flex().items_center().gap_2();
            if unanalyzed_supported_count > 0 {
                row = row.child(
                    div()
                        .id("dash-analyze-all")
                        .px_3()
                        .py(px(5.0))
                        .rounded_md()
                        .bg(rgb(theme::ACCENT))
                        .hover(|s| s.bg(rgb(theme::ACCENT_HOVER)))
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::ACCENT_TEXT))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.analyze_all_dashboard_games(cx);
                        }))
                        .child(format!("Analyze all ({unanalyzed_supported_count})")),
                );
            }
            if is_own && !self.dashboard.saved_games.is_empty() {
                row = row.child(
                    div()
                        .id("clear-saved-games-btn")
                        .px_3()
                        .py(px(5.0))
                        .rounded_md()
                        .bg(rgb(theme::ROW_ALT))
                        .border_1()
                        .border_color(rgb(theme::CARD_BORDER))
                        .hover(|s| s.bg(rgb(theme::ERROR_BG)).text_color(rgb(theme::ERROR_TEXT)))
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .cursor_pointer()
                        .on_click(cx.listener(|app, _, _, cx| app.clear_saved_games(cx)))
                        .child("Clear all"),
                );
            }
            row.into_any_element()
        };

        // Compact 1-click filter pills
        let pill = |label: &'static str, selected: bool, id: &'static str, on_pick: Box<dyn Fn(&mut ReviewApp, &mut Context<ReviewApp>)>| {
            div()
                .id(id)
                .px_2()
                .py(px(3.0))
                .rounded_full()
                .bg(rgb(if selected {
                    theme::ACCENT
                } else {
                    theme::ROW_ALT
                }))
                .border_1()
                .border_color(rgb(if selected {
                    theme::ACCENT
                } else {
                    theme::CARD_BORDER
                }))
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(if selected {
                    theme::ACCENT_TEXT
                } else {
                    theme::TEXT_SECONDARY
                }))
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| {
                    on_pick(app, cx);
                }))
                .child(label)
        };

        let filters = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(5.0))
                    .child(pill("All", self.dashboard.time_filter == TimeFilter::All, "flt-tc-all", Box::new(|a, cx| { a.dashboard.time_filter = TimeFilter::All; cx.notify(); })))
                    .child(pill("Bullet", self.dashboard.time_filter == TimeFilter::Bullet, "flt-tc-bullet", Box::new(|a, cx| { a.dashboard.time_filter = TimeFilter::Bullet; cx.notify(); })))
                    .child(pill("Blitz", self.dashboard.time_filter == TimeFilter::Blitz, "flt-tc-blitz", Box::new(|a, cx| { a.dashboard.time_filter = TimeFilter::Blitz; cx.notify(); })))
                    .child(pill("Rapid", self.dashboard.time_filter == TimeFilter::Rapid, "flt-tc-rapid", Box::new(|a, cx| { a.dashboard.time_filter = TimeFilter::Rapid; cx.notify(); })))
                    .child(pill("Daily", self.dashboard.time_filter == TimeFilter::Daily, "flt-tc-daily", Box::new(|a, cx| { a.dashboard.time_filter = TimeFilter::Daily; cx.notify(); }))),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(5.0))
                    .child(pill("Any color", self.dashboard.color_filter == ColorFilter::All, "flt-col-all", Box::new(|a, cx| { a.dashboard.color_filter = ColorFilter::All; cx.notify(); })))
                    .child(pill("White", self.dashboard.color_filter == ColorFilter::White, "flt-col-w", Box::new(|a, cx| { a.dashboard.color_filter = ColorFilter::White; cx.notify(); })))
                    .child(pill("Black", self.dashboard.color_filter == ColorFilter::Black, "flt-col-b", Box::new(|a, cx| { a.dashboard.color_filter = ColorFilter::Black; cx.notify(); })))
                    .child(div().w(px(1.0)).h(px(14.0)).bg(rgb(theme::CARD_DIVIDER)))
                    .child(pill("Any result", self.dashboard.result_filter == ResultFilter::All, "flt-res-all", Box::new(|a, cx| { a.dashboard.result_filter = ResultFilter::All; cx.notify(); })))
                    .child(pill("Win", self.dashboard.result_filter == ResultFilter::Win, "flt-res-w", Box::new(|a, cx| { a.dashboard.result_filter = ResultFilter::Win; cx.notify(); })))
                    .child(pill("Loss", self.dashboard.result_filter == ResultFilter::Loss, "flt-res-l", Box::new(|a, cx| { a.dashboard.result_filter = ResultFilter::Loss; cx.notify(); })))
                    .child(pill("Draw", self.dashboard.result_filter == ResultFilter::Draw, "flt-res-d", Box::new(|a, cx| { a.dashboard.result_filter = ResultFilter::Draw; cx.notify(); })))
                    .child(div().w(px(1.0)).h(px(14.0)).bg(rgb(theme::CARD_DIVIDER)))
                    .child(pill("All", self.dashboard.analyzed_filter == AnalyzedFilter::All, "flt-an-all", Box::new(|a, cx| { a.dashboard.analyzed_filter = AnalyzedFilter::All; cx.notify(); })))
                    .child(pill("Analyzed", self.dashboard.analyzed_filter == AnalyzedFilter::Analyzed, "flt-an-yes", Box::new(|a, cx| { a.dashboard.analyzed_filter = AnalyzedFilter::Analyzed; cx.notify(); })))
                    .child(pill("Unanalyzed", self.dashboard.analyzed_filter == AnalyzedFilter::Unanalyzed, "flt-an-no", Box::new(|a, cx| { a.dashboard.analyzed_filter = AnalyzedFilter::Unanalyzed; cx.notify(); }))),
            );

        let mut list = div().flex().flex_col().gap_2();
        if merged_count == 0 && !self.dashboard.loading {
            list = list.child(
                div()
                    .p_5()
                    .rounded_xl()
                    .bg(rgb(theme::CARD_BG))
                    .border_1()
                    .border_color(rgb(theme::CARD_BORDER))
                    .text_sm()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(if self.dashboard.settings.home_username.is_none() {
                        "Enter your Chess.com username above to load and save your games."
                    } else {
                        "No games found for this player."
                    }),
            );
        } else if filtered.is_empty() && !self.dashboard.loading {
            list = list.child(
                div()
                    .p_5()
                    .rounded_xl()
                    .bg(rgb(theme::CARD_BG))
                    .border_1()
                    .border_color(rgb(theme::CARD_BORDER))
                    .text_sm()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("No games match the selected filters."),
            );
        } else {
            for game in filtered {
                let game_id = game.id.clone();
                let click_id = game_id.clone();
                let analyze_id = game_id.clone();
                let remove_id = game_id.clone();
                let selected = self.dashboard.selected_game_id.as_deref() == Some(&game_id);
                let analysis_state = self.dashboard.analyses.get(&game_id);
                let supported = game.is_supported();
                let player_side = game.color_for_player(viewer).unwrap_or(Color::White);
                let result_text = game.result_for_player(viewer);

                let (result_bg, result_ink) = match result_text {
                    "Win" => (theme::SAGE_SOFT, theme::ACCENT),
                    "Loss" => (theme::ERROR_BG, theme::ERROR_TEXT),
                    _ => (theme::ROW_ALT, theme::TEXT_SECONDARY),
                };

                let white_label = format_player_with_rating(&game.white_username, game.white_rating);
                let black_label = format_player_with_rating(&game.black_username, game.black_rating);

                let is_active_job =
                    self.dashboard.active_engine_game_id.as_deref() == Some(game_id.as_str());
                let is_queued = self.dashboard.engine_queue.iter().any(|id| id == &game_id);
                let is_completed = analysis_state.is_some_and(|st| st.completed);

                let (btn_label, btn_disabled) = if !supported {
                    ("Unsupported", true)
                } else if is_active_job {
                    ("Analyzing…", true)
                } else if is_queued {
                    ("Queued", true)
                } else if is_completed {
                    ("Review", false)
                } else {
                    ("Analyze", false)
                };

                let mut analyze_btn = div()
                    .id(SharedString::from(format!("dash-analyze-{game_id}")))
                    .flex_shrink_0()
                    .px_3()
                    .py(px(5.0))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(theme::CARD_BORDER))
                    .bg(rgb(if btn_disabled {
                        theme::ROW_ALT
                    } else {
                        theme::CARD_BG
                    }))
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(if btn_disabled {
                        theme::TEXT_MUTED
                    } else {
                        theme::TEXT_PRIMARY
                    }))
                    .child(btn_label);
                if !btn_disabled {
                    analyze_btn = analyze_btn
                        .hover(|style| {
                            style
                                .bg(rgb(theme::ACCENT))
                                .text_color(rgb(theme::ACCENT_TEXT))
                                .border_color(rgb(theme::ACCENT))
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            if is_completed {
                                app.view_dashboard_game(&analyze_id, cx);
                            } else {
                                app.analyze_dashboard_game(analyze_id.clone(), cx);
                            }
                        }));
                }

                let mut card = div()
                    .id(SharedString::from(format!("dash-game-{game_id}")))
                    .px_3()
                    .py(px(9.0))
                    .rounded_lg()
                    .bg(rgb(if selected {
                        theme::SAGE_SOFT
                    } else {
                        theme::CARD_BG
                    }))
                    .border_1()
                    .border_color(rgb(if selected {
                        theme::SAGE_SELECTED_BORDER
                    } else {
                        theme::CARD_BORDER
                    }))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .cursor_pointer()
                    .hover(|style| style.border_color(rgb(theme::SAGE_SELECTED_BORDER)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.dashboard.selected_game_id = Some(click_id.clone());
                        cx.notify();
                    }));
                if selected {
                    card = card.border_l_4().border_color(rgb(theme::ACCENT));
                }
                card = card
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .w(px(20.0))
                                    .h(px(20.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(piece_token(Piece::Pawn, player_side, 17.0)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(rgb(theme::TEXT_PRIMARY))
                                            .truncate()
                                            .child(white_label),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme::TEXT_SECONDARY))
                                            .truncate()
                                            .child(black_label),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .w(px(46.0))
                                    .py(px(3.0))
                                    .rounded_md()
                                    .bg(rgb(result_bg))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(result_ink))
                                    .child(result_text),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .w(px(80.0))
                                    .flex()
                                    .flex_col()
                                    .items_start()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::TEXT_PRIMARY))
                                            .truncate()
                                            .child(game.time_control_display.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme::TEXT_MUTED))
                                            .child(game.date_display.clone()),
                                    ),
                            )
                            .child(analyze_btn)
                            .child(
                                div()
                                    .id(SharedString::from(format!("dash-remove-{game_id}")))
                                    .flex_shrink_0()
                                    .px(px(5.0))
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .hover(|s| {
                                        s.bg(rgb(theme::ERROR_BG)).text_color(rgb(theme::ERROR_TEXT))
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        cx.stop_propagation();
                                        app.remove_saved_game(&remove_id, cx);
                                    }))
                                    .child("×"),
                            ),
                    );

                if let Some(st) = analysis_state {
                    if let Some((done, total)) = st.progress {
                        let frac = if total == 0 {
                            0.0
                        } else {
                            done as f32 / total as f32
                        };
                        card = card.child(
                            div()
                                .pt_1()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .h(px(5.0))
                                        .rounded_full()
                                        .bg(rgb(theme::SURFACE_MUTED))
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative(frac))
                                                .rounded_full()
                                                .bg(rgb(theme::ACCENT)),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(theme::TEXT_SECONDARY))
                                        .child(format!("{done}/{total}")),
                                ),
                        );
                    } else if let Some(acc) = st.accuracy {
                        let (l_label, l_val, r_label, r_val) = if is_own {
                            if player_side == Color::White {
                                ("You", acc.white, "Opponent", acc.black)
                            } else {
                                ("You", acc.black, "Opponent", acc.white)
                            }
                        } else {
                            ("W", acc.white, "B", acc.black)
                        };
                        card = card.child(
                            div()
                                .pl(px(28.0))
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::ACCENT))
                                .child(format!(
                                    "Accuracy (est.): {l_label} {l_val:.1}% · {r_label} {r_val:.1}%"
                                )),
                        );
                    } else if let Some(err) = &st.error {
                        card = card.child(
                            div()
                                .pl(px(28.0))
                                .text_xs()
                                .text_color(rgb(theme::ERROR_TEXT))
                                .child(err.clone()),
                        );
                    }
                } else if !supported {
                    card = card.child(
                        div()
                            .pl(px(28.0))
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(game.unsupported_reason().unwrap_or_default()),
                    );
                }

                list = list.child(card);
            }
        }

        div()
            .flex_1()
            .min_w(px(360.0))
            .max_w(px(540.0))
            .h_full()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_base()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(if is_own {
                                format!("Your Games ({merged_count})")
                            } else {
                                format!("Recent Games ({merged_count})")
                            }),
                    )
                    .child(batch_controls),
            )
            .child(div().flex_shrink_0().child(filters))
            .child(
                div()
                    .id("dash-games-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .pr_1()
                    .child(list),
            )
    }

    fn dashboard_analysis_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected_game = self
            .dashboard
            .selected_game_id
            .as_deref()
            .and_then(|id| self.find_dashboard_game(id));

        let Some(game) = selected_game else {
            return div()
                .flex_1()
                .min_w(px(360.0))
                .p_5()
                .rounded_xl()
                .bg(rgb(theme::CARD_BG))
                .border_1()
                .border_color(rgb(theme::CARD_BORDER))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_lg()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child("Game Analysis"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("Select a game and click Analyze to evaluate it inline with Stockfish."),
                )
                .into_any_element();
        };

        let is_own = self.dashboard.is_viewing_own_games();
        let viewer = self
            .dashboard
            .viewed_username
            .as_deref()
            .or(self.dashboard.settings.home_username.as_deref())
            .unwrap_or("");
        let viewer_side = game.color_for_player(viewer);
        let white_display = if is_own && viewer_side == Some(Color::White) {
            "You"
        } else if is_own && viewer_side == Some(Color::Black) {
            "Opponent"
        } else {
            game.white_username.as_str()
        };
        let black_display = if is_own && viewer_side == Some(Color::Black) {
            "You"
        } else if is_own && viewer_side == Some(Color::White) {
            "Opponent"
        } else {
            game.black_username.as_str()
        };

        let analysis_state = self.dashboard.analyses.get(&game.id);
        let status_pill = match analysis_state {
            Some(st) if st.completed => ("Completed ✓", theme::SAGE_SOFT, theme::NOTICE_TEXT),
            Some(st) if st.progress.is_some() => ("Analyzing…", theme::NOTICE_BG, theme::ACCENT),
            Some(st) if st.error.is_some() => ("Issue", theme::ERROR_BG, theme::ERROR_TEXT),
            _ => ("Not analyzed", theme::ROW_ALT, theme::TEXT_MUTED),
        };

        let white_avatar = if game.white_username.eq_ignore_ascii_case(viewer) {
            self.dashboard.avatar.clone()
        } else {
            None
        };
        let black_avatar = if game.black_username.eq_ignore_ascii_case(viewer) {
            self.dashboard.avatar.clone()
        } else {
            None
        };

        let white_accuracy = analysis_state.and_then(|s| s.accuracy).map(|a| a.white);
        let black_accuracy = analysis_state.and_then(|s| s.accuracy).map(|a| a.black);

        let graph_mode = self.dashboard.graph_mode;
        let graph_values: Vec<Option<f32>> = analysis_state
            .map(|st| {
                st.results
                    .iter()
                    .map(|entry| entry.as_ref().map(super::panels::compressed_eval_unit))
                    .collect()
            })
            .unwrap_or_default();

        let num_points = graph_values.len();
        let total_plies = num_points.saturating_sub(1);
        let graph_marks = analysis_state
            .map(|st| st.marks.clone())
            .unwrap_or_default();
        let graph_canvas = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                super::panels::paint_evaluation_graph(bounds, window, &graph_values, &graph_marks);
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let mut hit_strips = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0();
        for ply in 0..num_points {
            let (start, end) = super::panels::eval_graph_hit_range(ply, total_plies);
            hit_strips = hit_strips.child(
                div()
                    .id(SharedString::from(format!("dash-graph-ply-{ply}")))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(start))
                    .w(relative((end - start).max(0.0)))
                    .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                        if *hovered {
                            if app.dashboard.hovered_graph_ply != Some(ply) {
                                app.dashboard.hovered_graph_ply = Some(ply);
                                cx.notify();
                            }
                        } else if app.dashboard.hovered_graph_ply == Some(ply) {
                            app.dashboard.hovered_graph_ply = None;
                            cx.notify();
                        }
                    })),
            );
        }

        let hover_tooltip = self.dashboard.hovered_graph_ply.and_then(|ply| {
            let entry = analysis_state?.results.get(ply)?.as_ref()?;
            let score_text = match graph_mode {
                GraphMode::Evaluation => super::panels::real_eval_label(entry),
                GraphMode::WinProbability => {
                    let pct = (super::panels::compressed_eval_unit(entry) * 100.0).round();
                    format!("{pct:.0}%")
                }
            };
            let move_text = if ply == 0 {
                "Start".to_string()
            } else {
                format!("Move {}", (ply + 1) / 2)
            };
            Some(format!("{move_text} · {score_text}"))
        });

        let y_labels: [&'static str; 3] = match graph_mode {
            GraphMode::Evaluation => ["W", "0", "B"],
            GraphMode::WinProbability => ["100%", "50%", "0%"],
        };
        let ticks = super::panels::x_axis_move_ticks(total_plies);

        let (white_counts, black_counts) = analysis_state
            .map(|s| (s.white_counts.clone(), s.black_counts.clone()))
            .unwrap_or_default();

        let view_id = game.id.clone();
        let copy_pgn = game.pgn.clone();
        let analyze_id = game.id.clone();
        let show_analyze_cta = game.is_supported()
            && !analysis_state.is_some_and(|s| s.completed || s.progress.is_some());

        let mut card = div()
            .id("dash-analysis-scroll")
            .flex_1()
            .min_w(px(360.0))
            .h_full()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .p_5()
            .rounded_xl()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(theme::SAGE_SELECTED_BORDER))
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child("Game Analysis"),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py(px(3.0))
                                    .rounded_full()
                                    .bg(rgb(status_pill.1))
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(status_pill.2))
                                    .child(status_pill.0),
                            ),
                    )
                    .child(if show_analyze_cta {
                        self.action_button("Analyze", "dash-detail-analyze", cx, move |app, cx| {
                            app.analyze_dashboard_game(analyze_id.clone(), cx)
                        })
                        .into_any_element()
                    } else {
                        div().into_any_element()
                    }),
            )
            .child(
                div()
                    .p_3()
                    .rounded_xl()
                    .bg(rgb(theme::ROW_ALT))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(matchup_player_block(
                        white_display,
                        game.white_rating,
                        white_accuracy,
                        white_avatar,
                        game.white_won == Some(true),
                        false,
                    ))
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_4()
                            .py_2()
                            .rounded_lg()
                            .bg(rgb(theme::CARD_BG))
                            .border_1()
                            .border_color(rgb(theme::CARD_BORDER))
                            .text_base()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(game.result_label.replace('-', " – ")),
                    )
                    .child(matchup_player_block(
                        black_display,
                        game.black_rating,
                        black_accuracy,
                        black_avatar,
                        game.white_won == Some(false),
                        true,
                    )),
            );

        if let Some((done, total)) = analysis_state.and_then(|s| s.progress) {
            let frac = if total == 0 {
                0.0
            } else {
                done as f32 / total as f32
            };
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .h(px(6.0))
                            .rounded_full()
                            .bg(rgb(theme::SURFACE_MUTED))
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(frac))
                                    .rounded_full()
                                    .bg(rgb(theme::ACCENT)),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(format!("{done}/{total}")),
                    ),
            );
        }

        if let Some(err) = analysis_state.and_then(|s| s.error.as_deref()) {
            card = card.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(theme::ERROR_BG))
                    .text_xs()
                    .text_color(rgb(theme::ERROR_TEXT))
                    .child(err.to_string()),
            );
        }

        card = card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::TEXT_SECONDARY))
                                            .child(match graph_mode {
                                                GraphMode::Evaluation => "Evaluation (White)",
                                                GraphMode::WinProbability => {
                                                    "Win Probability (White)"
                                                }
                                            }),
                                    )
                                    .child(if let Some(tip) = hover_tooltip {
                                        div()
                                            .px_2()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgb(theme::ROW_ALT))
                                            .border_1()
                                            .border_color(rgb(theme::CARD_BORDER))
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(rgb(theme::TEXT_PRIMARY))
                                            .child(tip)
                                            .into_any_element()
                                    } else {
                                        div().into_any_element()
                                    }),
                            )
                            .child(
                                div()
                                    .p(px(2.0))
                                    .rounded_full()
                                    .bg(rgb(theme::SURFACE_MUTED))
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .child(graph_mode_button(
                                        "Evaluation",
                                        GraphMode::Evaluation,
                                        graph_mode,
                                        cx,
                                    ))
                                    .child(graph_mode_button(
                                        "Win Probability",
                                        GraphMode::WinProbability,
                                        graph_mode,
                                        cx,
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .h(px(172.0))
                                    .w_full()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .w(px(36.0))
                                            .h_full()
                                            .py(px(2.0))
                                            .flex()
                                            .flex_col()
                                            .justify_between()
                                            .items_end()
                                            .children(y_labels.into_iter().map(|lbl| {
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(theme::TEXT_MUTED))
                                                    .child(lbl)
                                            })),
                                    )
                                    .child(
                                        div()
                                            .relative()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .h_full()
                                            .rounded_lg()
                                            .overflow_hidden()
                                            .bg(rgb(theme::GRAPH_BG))
                                            .border_1()
                                            .border_color(rgb(theme::CARD_DIVIDER))
                                            .child(graph_canvas)
                                            .child(hit_strips),
                                    ),
                            )
                            .child(if total_plies > 0 {
                                let mut axis = div().ml(px(44.0)).relative().h(px(14.0));
                                for (ply, label) in ticks {
                                    let frac = super::panels::eval_graph_x_frac(ply, total_plies);
                                    axis = axis.child(
                                        div()
                                            .absolute()
                                            .top_0()
                                            .left(relative(frac))
                                            .ml(px(if frac > 0.9 { -14.0 } else { -4.0 }))
                                            .text_xs()
                                            .text_color(rgb(theme::TEXT_MUTED))
                                            .child(label),
                                    );
                                }
                                axis.into_any_element()
                            } else {
                                div().into_any_element()
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(player_error_card(
                        white_display,
                        &white_counts,
                        game.white_won == Some(true),
                    ))
                    .child(player_error_card(
                        black_display,
                        &black_counts,
                        game.white_won == Some(false),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("ⓘ")
                    .child("Accuracy is our own estimate, calculated from win-probability loss per move (Lichess method)."),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(theme::CARD_DIVIDER))
                    .child(
                        div()
                            .id("dash-view-game")
                            .px_4()
                            .py_2()
                            .rounded_lg()
                            .bg(rgb(theme::ROW_ALT))
                            .border_1()
                            .border_color(rgb(theme::CARD_BORDER))
                            .hover(|style| style.bg(rgb(theme::SURFACE_MUTED)))
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.view_dashboard_game(&view_id, cx);
                            }))
                            .child("View Game"),
                    )
                    .child(
                        div()
                            .id("dash-copy-pgn")
                            .px_4()
                            .py_2()
                            .rounded_lg()
                            .bg(rgb(theme::ROW_ALT))
                            .border_1()
                            .border_color(rgb(theme::CARD_BORDER))
                            .hover(|style| style.bg(rgb(theme::SURFACE_MUTED)))
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .cursor_pointer()
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if let Some(pgn) = &copy_pgn {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        pgn.clone(),
                                    ));
                                    app.dashboard.status_notice =
                                        Some("PGN copied to clipboard.".into());
                                    cx.notify();
                                }
                            }))
                            .child("Copy PGN"),
                    ),
            );

        card.into_any_element()
    }
}

fn matchup_player_block(
    name: &str,
    rating: Option<u32>,
    accuracy: Option<f64>,
    avatar: Option<Arc<Image>>,
    won: bool,
    align_right: bool,
) -> impl IntoElement {
    let avatar_box = if let Some(img_data) = avatar {
        img(img_data)
            .w(px(40.0))
            .h(px(40.0))
            .rounded_lg()
            .into_any_element()
    } else {
        let initial = name
            .chars()
            .next()
            .unwrap_or('?')
            .to_ascii_uppercase()
            .to_string();
        div()
            .w(px(40.0))
            .h(px(40.0))
            .rounded_lg()
            .bg(rgb(theme::SURFACE_MUTED))
            .flex()
            .items_center()
            .justify_center()
            .text_sm()
            .font_weight(gpui::FontWeight::BOLD)
            .text_color(rgb(theme::TEXT_SECONDARY))
            .child(initial)
            .into_any_element()
    };

    let name_line = if won {
        format!("{} ♛", format_player_with_rating(name, rating))
    } else {
        format_player_with_rating(name, rating)
    };
    let acc_line = accuracy.map_or_else(
        || "Not analyzed".into(),
        |v| format!("Accuracy (est.): {v:.1}%"),
    );

    let text_col = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .min_w(px(0.0))
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(theme::TEXT_PRIMARY))
                .truncate()
                .child(name_line),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::TEXT_SECONDARY))
                .child(acc_line),
        );

    let row = div().flex().items_center().gap_2().flex_1().min_w(px(0.0));
    if align_right {
        row.justify_end().child(text_col).child(avatar_box)
    } else {
        row.child(avatar_box).child(text_col)
    }
}

fn format_player_with_rating(username: &str, rating: Option<u32>) -> String {
    match rating {
        Some(r) => format!("{username} ({r})"),
        None => username.to_string(),
    }
}

fn graph_mode_button(
    label: &'static str,
    mode: GraphMode,
    current: GraphMode,
    cx: &mut Context<ReviewApp>,
) -> impl IntoElement {
    let selected = mode == current;
    div()
        .id(SharedString::from(format!("dash-mode-{label}")))
        .px_3()
        .py(px(3.0))
        .rounded_full()
        .bg(rgb(if selected {
            theme::ACCENT
        } else {
            theme::SURFACE_MUTED
        }))
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(if selected {
            theme::ACCENT_TEXT
        } else {
            theme::TEXT_SECONDARY
        }))
        .cursor_pointer()
        .on_click(cx.listener(move |app, _, _, cx| {
            app.dashboard.graph_mode = mode;
            cx.notify();
        }))
        .child(label)
}

fn player_error_card(name: &str, counts: &PlayerErrorCounts, won: bool) -> impl IntoElement {
    div()
        .flex_1()
        .min_w(px(0.0))
        .p_3()
        .rounded_xl()
        .bg(rgb(theme::ROW_ALT))
        .border_1()
        .border_color(rgb(theme::CARD_DIVIDER))
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(theme::TEXT_PRIMARY))
                .truncate()
                .child(if won {
                    format!("{name} ♛")
                } else {
                    name.to_string()
                }),
        )
        .child(error_count_row(
            MoveLabel::Inaccuracy,
            "Inaccuracies",
            counts.inaccuracies,
        ))
        .child(error_count_row(
            MoveLabel::Mistake,
            "Mistakes",
            counts.mistakes,
        ))
        .child(error_count_row(
            MoveLabel::Blunder,
            "Blunders",
            counts.blunders,
        ))
}

fn error_count_row(label: MoveLabel, title: &'static str, count: usize) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(move_label_icon(label, 16.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(title),
                ),
        )
        .child(
            div()
                .text_xs()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(theme::TEXT_PRIMARY))
                .child(count.to_string()),
        )
}

fn count_errors(
    game: &Game,
    results: &[Option<engine::Analysis>],
) -> (PlayerErrorCounts, PlayerErrorCounts) {
    let mut white = PlayerErrorCounts::default();
    let mut black = PlayerErrorCounts::default();
    let assessments = move_labels::assess_game(&game.moves, &game.positions, results);
    for (ply, assessment) in assessments.into_iter().enumerate() {
        let Some(assessment) = assessment else {
            continue;
        };
        let counts = if game.positions[ply].side_to_move() == Color::White {
            &mut white
        } else {
            &mut black
        };
        match assessment.label {
            MoveLabel::Inaccuracy => counts.inaccuracies += 1,
            MoveLabel::Mistake => counts.mistakes += 1,
            MoveLabel::Blunder => counts.blunders += 1,
            _ => {}
        }
    }
    (white, black)
}

fn games_word(count: usize) -> &'static str {
    if count == 1 {
        "game"
    } else {
        "games"
    }
}

fn stat_sample_caption(
    analyzed_count: usize,
    total_games: usize,
    is_own: bool,
    viewer: &str,
) -> Option<String> {
    if analyzed_count > 0 {
        let count_phrase = if analyzed_count == 1 {
            "1 analyzed game".to_string()
        } else {
            format!("last {analyzed_count} analyzed games")
        };
        if is_own {
            Some(format!("Based on your {count_phrase}"))
        } else {
            let owner = if viewer.trim().is_empty() {
                "this player"
            } else {
                viewer.trim()
            };
            Some(format!("Based on {owner}'s {count_phrase}"))
        }
    } else if total_games > 0 {
        if is_own {
            Some("No analyzed games yet".to_string())
        } else {
            let owner = if viewer.trim().is_empty() {
                "this player"
            } else {
                viewer.trim()
            };
            Some(format!("No analyzed games for {owner} yet"))
        }
    } else {
        None
    }
}

fn collect_error_marks(
    game: &Game,
    results: &[Option<engine::Analysis>],
) -> Vec<(usize, Option<u32>)> {
    let assessments = move_labels::assess_game(&game.moves, &game.positions, results);
    assessments
        .into_iter()
        .enumerate()
        .map(|(ply, assessment)| {
            let color = match assessment.map(|a| a.label) {
                Some(MoveLabel::Inaccuracy) => Some(0xe6b422ff),
                Some(MoveLabel::Mistake) => Some(0xe07b24ff),
                Some(MoveLabel::Blunder) => Some(0xc93b32ff),
                _ => None,
            };
            (ply + 1, color)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_game(id: &str, white: &str, black: &str, tc: &str, white_won: Option<bool>, end_time: Option<i64>) -> RecentGame {
        RecentGame {
            id: id.into(),
            white_username: white.into(),
            white_rating: Some(1500),
            black_username: black.into(),
            black_rating: Some(1480),
            result_label: match white_won {
                Some(true) => "1-0".into(),
                Some(false) => "0-1".into(),
                None => "½-½".into(),
            },
            white_won,
            time_class: tc.into(),
            time_control_display: format!("{tc} 3+0"),
            date_display: "Dec 31, 2026".into(),
            end_time,
            rules: "chess".into(),
            pgn: Some("1. e4 e5".into()),
            url: None,
        }
    }

    #[test]
    fn merged_games_hides_other_players_saved_games_and_deduplicates() {
        let mut st = DashboardState::default();
        st.settings.home_username = Some("Me".into());
        st.viewed_username = Some("me".into());
        st.saved_games = vec![
            mk_game("g1", "Me", "Opp1", "Blitz", Some(true), Some(100)),
            mk_game("other", "Someone", "Else", "Rapid", Some(true), Some(200)),
        ];
        st.fetched_games = vec![
            mk_game("g2", "Opp2", "me", "Rapid", Some(false), Some(300)),
            mk_game("g1", "Me", "Opp1", "Blitz", Some(true), Some(100)),
        ];
        let merged = st.merged_games();
        let ids: Vec<&str> = merged.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, vec!["g2", "g1"]);
    }

    #[test]
    fn filters_apply_by_time_color_result_and_analyzed() {
        let mut st = DashboardState::default();
        st.settings.home_username = Some("Me".into());
        st.viewed_username = Some("me".into());
        st.fetched_games = vec![
            mk_game("g1", "Me", "Opp1", "Blitz", Some(true), Some(300)),
            mk_game("g2", "Opp2", "Me", "Rapid", Some(true), Some(200)),
            mk_game("g3", "Me", "Opp3", "Blitz", None, Some(100)),
        ];
        st.time_filter = TimeFilter::Blitz;
        assert_eq!(st.filtered_games().len(), 2);
        st.result_filter = ResultFilter::Win;
        assert_eq!(st.filtered_games().len(), 1);
        assert_eq!(st.filtered_games()[0].id, "g1");
        st.analyzed_filter = AnalyzedFilter::Analyzed;
        assert_eq!(st.filtered_games().len(), 0);
    }

    #[test]
    fn stat_sample_caption_uses_plain_language_and_singular_plural() {
        assert_eq!(stat_sample_caption(0, 0, true, "me"), None);
        assert_eq!(
            stat_sample_caption(0, 5, true, "me").as_deref(),
            Some("No analyzed games yet")
        );
        assert_eq!(
            stat_sample_caption(0, 5, false, "hikaru").as_deref(),
            Some("No analyzed games for hikaru yet")
        );
        assert_eq!(
            stat_sample_caption(1, 5, true, "me").as_deref(),
            Some("Based on your 1 analyzed game")
        );
        assert_eq!(
            stat_sample_caption(10, 10, true, "me").as_deref(),
            Some("Based on your last 10 analyzed games")
        );
        assert_eq!(
            stat_sample_caption(1, 3, false, "hikaru").as_deref(),
            Some("Based on hikaru's 1 analyzed game")
        );
        assert_eq!(
            stat_sample_caption(8, 10, false, "hikaru").as_deref(),
            Some("Based on hikaru's last 8 analyzed games")
        );
    }
}
