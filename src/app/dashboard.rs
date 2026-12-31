use super::{
    AppPage, ReviewApp, analysis, board::piece_token, move_label_icon, move_label_square_color,
    theme,
};
use crate::{
    accuracy::GameAccuracy,
    chess_com::{self, DashboardPayload, PlayerProfile, RecentGame},
    engine,
    game::Game,
    move_labels::{self, MoveLabel},
};
use chess::{Color, Piece};
use gpui::{
    Context, Image, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, PathBuilder,
    SharedString, StatefulInteractiveElement, Styled, canvas, div, img, point, px, relative, rgb,
    rgba,
};
use std::{
    collections::HashMap,
    sync::{Arc, atomic::Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GraphMode {
    Evaluation,
    WinProbability,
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
    pub cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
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
            cancel: None,
        }
    }
}

pub(super) struct DashboardState {
    pub username_input: String,
    pub input_focused: bool,
    pub loading: bool,
    pub fetch_run_id: u64,
    pub error: Option<String>,
    pub profile: Option<PlayerProfile>,
    pub avatar: Option<Arc<Image>>,
    pub games: Vec<RecentGame>,
    pub saved_games: Vec<RecentGame>,
    pub selected_game_id: Option<String>,
    pub graph_mode: GraphMode,
    pub hovered_graph_ply: Option<usize>,
    pub analyses: HashMap<String, DashboardGameAnalysis>,
    pub status_notice: Option<String>,
}

impl Default for DashboardState {
    fn default() -> Self {
        let saved_games = chess_com::load_saved_games();
        let selected_game_id = saved_games.first().map(|g| g.id.clone());
        Self {
            username_input: String::new(),
            input_focused: false,
            loading: false,
            fetch_run_id: 0,
            error: None,
            profile: None,
            avatar: None,
            games: Vec::new(),
            saved_games,
            selected_game_id,
            graph_mode: GraphMode::Evaluation,
            hovered_graph_ply: None,
            analyses: HashMap::new(),
            status_notice: None,
        }
    }
}

impl ReviewApp {
    pub(super) fn handle_dashboard_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.dashboard.input_focused {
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
                self.fetch_chess_com_profile(cx);
                true
            }
            "backspace" => {
                self.dashboard.username_input.pop();
                cx.notify();
                true
            }
            "escape" => {
                self.dashboard.input_focused = false;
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
                        return true;
                    }
                }
                false
            }
        }
    }

    fn find_dashboard_game(&self, game_id: &str) -> Option<&RecentGame> {
        self.dashboard
            .games
            .iter()
            .find(|g| g.id == game_id)
            .or_else(|| self.dashboard.saved_games.iter().find(|g| g.id == game_id))
    }

    pub(super) fn refresh_dashboard_cached_analyses(&mut self) {
        let all_games: Vec<RecentGame> = self
            .dashboard
            .games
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
                if let Some(cached) =
                    analysis::load_cached_analysis(&key, parsed.positions.len())
                {
                    self.dashboard.analyses.insert(
                        g.id.clone(),
                        DashboardGameAnalysis::from_completed(&parsed, cached),
                    );
                }
            }
        }
    }

    pub(super) fn remove_saved_game(&mut self, game_id: &str, cx: &mut Context<Self>) {
        let before = self.dashboard.saved_games.len();
        self.dashboard.saved_games.retain(|g| g.id != game_id);
        if self.dashboard.saved_games.len() != before {
            chess_com::save_games(&self.dashboard.saved_games);
            if self.dashboard.selected_game_id.as_deref() == Some(game_id) {
                self.dashboard.selected_game_id = self
                    .dashboard
                    .games
                    .first()
                    .or_else(|| self.dashboard.saved_games.first())
                    .map(|g| g.id.clone());
            }
            cx.notify();
        }
    }

    pub(super) fn clear_saved_games(&mut self, cx: &mut Context<Self>) {
        if self.dashboard.saved_games.is_empty() {
            return;
        }
        self.dashboard.saved_games.clear();
        chess_com::save_games(&self.dashboard.saved_games);
        self.dashboard.status_notice = Some("Cleared saved games.".into());
        cx.notify();
    }

    pub(super) fn fetch_chess_com_profile(&mut self, cx: &mut Context<Self>) {
        let raw = self.dashboard.username_input.clone();
        if let Err(err) = chess_com::validate_username(&raw) {
            self.dashboard.error = Some(err.to_string());
            self.dashboard.loading = false;
            cx.notify();
            return;
        }
        for state in self.dashboard.analyses.values_mut() {
            if let Some(flag) = state.cancel.take() {
                flag.store(true, Ordering::SeqCst);
            }
        }
        self.dashboard.analyses.clear();
        self.dashboard.selected_game_id = None;
        self.dashboard.status_notice = None;
        self.dashboard.loading = true;
        self.dashboard.error = None;
        self.dashboard.fetch_run_id = self.dashboard.fetch_run_id.wrapping_add(1);
        let run_id = self.dashboard.fetch_run_id;

        let (sender, receiver) =
            async_channel::bounded::<Result<DashboardPayload, chess_com::FetchError>>(1);
        std::thread::spawn(move || {
            let result = chess_com::fetch_player_dashboard(&raw);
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
                        app.dashboard.username_input = payload.profile.username.clone();
                        app.dashboard.profile = Some(payload.profile);
                        app.dashboard.selected_game_id = payload
                            .games
                            .first()
                            .or_else(|| app.dashboard.saved_games.first())
                            .map(|g| g.id.clone());
                        let newly_saved =
                            chess_com::merge_saved_games(&mut app.dashboard.saved_games, &payload.games);
                        if newly_saved > 0 {
                            chess_com::save_games(&app.dashboard.saved_games);
                        }
                        app.dashboard.games = payload.games;
                        app.dashboard.error = None;
                        if newly_saved > 0 {
                            app.dashboard.status_notice = Some(format!(
                                "Saved {newly_saved} new {} to Your Games.",
                                if newly_saved == 1 { "game" } else { "games" }
                            ));
                        }
                        app.refresh_dashboard_cached_analyses();
                    }
                    Err(err) => {
                        app.dashboard.error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Loads the game into the Analysis screen and immediately starts Stockfish analysis
    /// (or shows cached results if already analyzed).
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
                    cancel: None,
                },
            );
            cx.notify();
            return;
        }
        let Some(pgn_text) = recent.pgn.clone() else {
            return;
        };

        self.active_page = AppPage::Analysis;
        self.dashboard.input_focused = false;
        self.load_pgn_text(&pgn_text, None, cx);
        self.notice = format!("{} vs {}", recent.white_username, recent.black_username);
        self.notice_is_error = false;
        if !self.has_game_analysis {
            self.analyze_game(cx);
        }
        cx.notify();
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

    pub(super) fn dashboard_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("dashboard-page")
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .h_full()
            .overflow_y_scroll()
            .px_7()
            .py_5()
            .flex()
            .flex_col()
            .gap_4()
            .on_click(cx.listener(|app, _, _, cx| {
                if app.dashboard.input_focused {
                    app.dashboard.input_focused = false;
                    cx.notify();
                }
            }))
            .child(self.dashboard_header())
            .child(self.dashboard_search_bar(cx))
            .child(self.dashboard_feedback_banner())
            .child(self.dashboard_profile_card())
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap_6()
                    .child(self.dashboard_games_section(cx))
                    .child(self.dashboard_analysis_card(cx)),
            )
            .child(self.dashboard_saved_games_section(cx))
    }

    fn dashboard_header(&self) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .text_3xl()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .child("Dashboard"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child("Fetch your Chess.com profile and analyze your recent games."),
            )
    }

    fn dashboard_search_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
        let text_color = if has_text {
            theme::TEXT_PRIMARY
        } else {
            theme::TEXT_MUTED
        };
        let loading = self.dashboard.loading;

        let mut fetch_btn = div()
            .id("fetch-chesscom-btn")
            .flex_shrink_0()
            .px_5()
            .py(px(9.0))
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
            .text_sm()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .flex()
            .items_center()
            .gap_2()
            .child(if loading { "Fetching…" } else { "Fetch" });
        if !loading {
            fetch_btn = fetch_btn
                .hover(|style| style.bg(rgb(theme::ACCENT_HOVER)))
                .cursor_pointer()
                .on_click(cx.listener(|app, _, _, cx| {
                    cx.stop_propagation();
                    app.fetch_chess_com_profile(cx);
                }));
        }

        let mut row = div()
            .id("chesscom-username-input")
            .w_full()
            .max_w(px(620.0))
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
                    .w(px(36.0))
                    .h(px(36.0))
                    .rounded_full()
                    .bg(rgb(theme::SAGE_SOFT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(piece_token(Piece::Pawn, Color::White, 22.0)),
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
                            .child("Chess.com username"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(if has_text {
                                gpui::FontWeight::BOLD
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(rgb(text_color))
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
                    .hover(|style| style.bg(rgb(theme::SURFACE_MUTED)))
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

        row.child(fetch_btn)
    }

    fn dashboard_feedback_banner(&self) -> impl IntoElement {
        if let Some(err) = &self.dashboard.error {
            return div()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(rgb(theme::ERROR_BG))
                .border_1()
                .border_color(rgb(0xe0b7b0))
                .text_xs()
                .text_color(rgb(theme::ERROR_TEXT))
                .child(err.clone())
                .into_any_element();
        }
        if let Some(notice) = &self.dashboard.status_notice {
            return div()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(rgb(theme::NOTICE_BG))
                .text_xs()
                .text_color(rgb(theme::NOTICE_TEXT))
                .child(notice.clone())
                .into_any_element();
        }
        div().into_any_element()
    }

    fn dashboard_profile_card(&self) -> impl IntoElement {
        let Some(profile) = &self.dashboard.profile else {
            if self.dashboard.loading {
                return div()
                    .p_5()
                    .rounded_xl()
                    .bg(rgb(theme::CARD_BG))
                    .border_1()
                    .border_color(rgb(theme::CARD_BORDER))
                    .text_sm()
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child("Loading profile and recent games from Chess.com…")
                    .into_any_element();
            }
            return div().into_any_element();
        };

        let avatar_el = if let Some(avatar) = &self.dashboard.avatar {
            img(Arc::clone(avatar))
                .w(px(80.0))
                .h(px(80.0))
                .rounded_xl()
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
                .w(px(80.0))
                .h(px(80.0))
                .rounded_xl()
                .bg(rgb(theme::SAGE_SOFT))
                .flex()
                .items_center()
                .justify_center()
                .text_2xl()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(theme::ACCENT))
                .child(initial)
                .into_any_element()
        };

        let full_name = profile.name.clone().unwrap_or_default();
        let country_line = match (&profile.country_code, &profile.country_name) {
            (Some(code), Some(name)) => format!("{name} ({code})"),
            (None, Some(name)) => name.clone(),
            (Some(code), None) => code.clone(),
            (None, None) => "—".into(),
        };

        div()
            .p_4()
            .rounded_xl()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
            .flex()
            .items_center()
            .gap_5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .min_w(px(260.0))
                    .child(avatar_el)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(rgb(theme::TEXT_PRIMARY))
                                            .truncate()
                                            .child(profile.username.clone()),
                                    )
                                    .child(
                                        div()
                                            .w(px(16.0))
                                            .h(px(16.0))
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
                                    .text_sm()
                                    .text_color(rgb(theme::TEXT_SECONDARY))
                                    .truncate()
                                    .child(if full_name.is_empty() {
                                        " ".into()
                                    } else {
                                        full_name
                                    }),
                            )
                            .child(
                                div()
                                    .mt_1()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .truncate()
                                    .child(country_line),
                            ),
                    ),
            )
            .child(
                div()
                    .w(px(1.0))
                    .h(px(64.0))
                    .bg(rgb(theme::CARD_DIVIDER)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(rating_tile("Bullet", profile.bullet, RatingIcon::Bullet))
                    .child(rating_tile("Blitz", profile.blitz, RatingIcon::Blitz))
                    .child(rating_tile("Rapid", profile.rapid, RatingIcon::Rapid)),
            )
            .into_any_element()
    }

    fn dashboard_games_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.dashboard.games.len();
        let fetched_user = self
            .dashboard
            .profile
            .as_ref()
            .map(|p| p.username.as_str())
            .unwrap_or("");
        let mut list = div().flex().flex_col().gap_2();

        if self.dashboard.profile.is_none() && !self.dashboard.loading {
            list = list.child(
                div()
                    .p_5()
                    .rounded_xl()
                    .bg(rgb(theme::CARD_BG))
                    .border_1()
                    .border_color(rgb(theme::CARD_BORDER))
                    .text_sm()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("Enter a Chess.com username above and click Fetch to load the last 10 games."),
            );
        } else if self.dashboard.profile.is_some() && count == 0 && !self.dashboard.loading {
            list = list.child(
                div()
                    .p_5()
                    .rounded_xl()
                    .bg(rgb(theme::CARD_BG))
                    .border_1()
                    .border_color(rgb(theme::CARD_BORDER))
                    .text_sm()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("No recent games found for this player."),
            );
        } else {
            for game in &self.dashboard.games {
                let game_id = game.id.clone();
                let click_id = game_id.clone();
                let analyze_id = game_id.clone();
                let selected = self.dashboard.selected_game_id.as_deref() == Some(&game_id);
                let analysis_state = self.dashboard.analyses.get(&game_id);
                let supported = game.is_supported();
                let player_is_white = game.white_username.eq_ignore_ascii_case(fetched_user);
                let player_side = if player_is_white {
                    Color::White
                } else {
                    Color::Black
                };

                let white_label = format_player_with_rating(&game.white_username, game.white_rating);
                let black_label = format_player_with_rating(&game.black_username, game.black_rating);

                let result_bg = match game.white_won {
                    Some(true) => theme::SAGE_SOFT,
                    Some(false) => theme::SURFACE_MUTED,
                    None => theme::ROW_ALT,
                };
                let result_ink = match game.white_won {
                    Some(true) => theme::ACCENT,
                    _ => theme::TEXT_PRIMARY,
                };

                let (btn_label, btn_disabled) = if !supported {
                    ("Unsupported", true)
                } else if analysis_state.is_some_and(|st| st.completed) {
                    ("Review", false)
                } else {
                    ("Analyze", false)
                };

                let mut analyze_btn = div()
                    .id(SharedString::from(format!("dash-analyze-{game_id}")))
                    .flex_shrink_0()
                    .px_3()
                    .py(px(6.0))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(if btn_disabled {
                        theme::CARD_BORDER
                    } else if selected {
                        theme::SAGE_SELECTED_BORDER
                    } else {
                        theme::CARD_BORDER
                    }))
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
                            app.analyze_dashboard_game(analyze_id.clone(), cx);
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
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(piece_token(Piece::Pawn, player_side, 18.0)),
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
                                    .py(px(4.0))
                                    .rounded_md()
                                    .bg(rgb(result_bg))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(result_ink))
                                    .child(game.result_label.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .w(px(84.0))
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
                            .child(analyze_btn),
                    );

                // Subtle inline status line when already analyzed, errored, or unsupported.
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
                        card = card.child(
                            div()
                                .pl(px(34.0))
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::ACCENT))
                                .child(format!(
                                    "Accuracy (est.): W {:.1}% · B {:.1}%",
                                    acc.white, acc.black
                                )),
                        );
                    } else if let Some(err) = &st.error {
                        card = card.child(
                            div()
                                .pl(px(34.0))
                                .text_xs()
                                .text_color(rgb(theme::ERROR_TEXT))
                                .child(err.clone()),
                        );
                    }
                } else if !supported {
                    card = card.child(
                        div()
                            .pl(px(34.0))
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
            .min_w(px(330.0))
            .max_w(px(500.0))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(format!("Recent Games ({count})")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Latest games from Chess.com, newest first."),
                    ),
            )
            .child(list)
    }

    fn dashboard_saved_games_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.dashboard.saved_games.len();
        let mut header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(format!("Your Games ({count})")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Fetched games saved locally across restarts."),
                    ),
            );

        if count > 0 {
            header = header.child(
                div()
                    .id("clear-saved-games-btn")
                    .px_3()
                    .py(px(5.0))
                    .rounded_md()
                    .bg(rgb(theme::ROW_ALT))
                    .border_1()
                    .border_color(rgb(theme::CARD_BORDER))
                    .hover(|style| style.bg(rgb(theme::ERROR_BG)).text_color(rgb(theme::ERROR_TEXT)))
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| app.clear_saved_games(cx)))
                    .child("Clear all"),
            );
        }

        let mut list = div().flex().flex_wrap().gap_3();
        if count == 0 {
            list = list.child(
                div()
                    .w_full()
                    .p_4()
                    .rounded_xl()
                    .bg(rgb(theme::CARD_BG))
                    .border_1()
                    .border_color(rgb(theme::CARD_BORDER))
                    .text_sm()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("No saved games yet. Games fetched from Chess.com are saved here automatically."),
            );
        } else {
            for game in &self.dashboard.saved_games {
                let game_id = game.id.clone();
                let click_id = game_id.clone();
                let analyze_id = game_id.clone();
                let remove_id = game_id.clone();
                let selected = self.dashboard.selected_game_id.as_deref() == Some(&game_id);
                let analysis_state = self.dashboard.analyses.get(&game_id);
                let supported = game.is_supported();
                let result_bg = match game.white_won {
                    Some(true) => theme::SAGE_SOFT,
                    Some(false) => theme::SURFACE_MUTED,
                    None => theme::ROW_ALT,
                };
                let (btn_label, btn_disabled) = if !supported {
                    ("Unsupported", true)
                } else if analysis_state.is_some_and(|st| st.completed) {
                    ("Review", false)
                } else {
                    ("Analyze", false)
                };

                let mut analyze_btn = div()
                    .id(SharedString::from(format!("saved-analyze-{game_id}")))
                    .px_2()
                    .py(px(4.0))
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
                            app.analyze_dashboard_game(analyze_id.clone(), cx);
                        }));
                }

                let mut card = div()
                    .id(SharedString::from(format!("saved-game-{game_id}")))
                    .w(px(310.0))
                    .p_3()
                    .rounded_xl()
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
                    .gap_2()
                    .cursor_pointer()
                    .hover(|style| style.border_color(rgb(theme::SAGE_SELECTED_BORDER)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.dashboard.selected_game_id = Some(click_id.clone());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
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
                                            .child(format_player_with_rating(
                                                &game.white_username,
                                                game.white_rating,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme::TEXT_SECONDARY))
                                            .truncate()
                                            .child(format_player_with_rating(
                                                &game.black_username,
                                                game.black_rating,
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py(px(3.0))
                                    .rounded_md()
                                    .bg(rgb(result_bg))
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child(game.result_label.clone()),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("saved-remove-{game_id}")))
                                    .flex_shrink_0()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded_sm()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .hover(|style| {
                                        style
                                            .bg(rgb(theme::ERROR_BG))
                                            .text_color(rgb(theme::ERROR_TEXT))
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        cx.stop_propagation();
                                        app.remove_saved_game(&remove_id, cx);
                                    }))
                                    .child("×"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .pt_1()
                            .border_t_1()
                            .border_color(rgb(theme::CARD_DIVIDER))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .truncate()
                                    .child(format!(
                                        "{} · {}",
                                        game.time_control_display, game.date_display
                                    )),
                            )
                            .child(analyze_btn),
                    );

                if let Some(acc) = analysis_state.and_then(|s| s.accuracy) {
                    card = card.child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::ACCENT))
                            .child(format!(
                                "Accuracy (est.): W {:.1}% · B {:.1}%",
                                acc.white, acc.black
                            )),
                    );
                }

                list = list.child(card);
            }
        }

        div()
            .w_full()
            .pt_3()
            .border_t_1()
            .border_color(rgb(theme::CARD_DIVIDER))
            .flex()
            .flex_col()
            .gap_3()
            .child(header)
            .child(list)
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
                        .child("Select a game and click Analyze to open it in the Analysis view with Stockfish."),
                )
                .into_any_element();
        };

        let fetched_user = self
            .dashboard
            .profile
            .as_ref()
            .map(|p| p.username.as_str())
            .unwrap_or("");
        let analysis_state = self.dashboard.analyses.get(&game.id);
        let status_pill = match analysis_state {
            Some(st) if st.completed => ("Completed ✓", theme::SAGE_SOFT, theme::NOTICE_TEXT),
            Some(st) if st.progress.is_some() => ("Analyzing…", theme::NOTICE_BG, theme::ACCENT),
            Some(st) if st.error.is_some() => ("Issue", theme::ERROR_BG, theme::ERROR_TEXT),
            _ => ("Not analyzed", theme::ROW_ALT, theme::TEXT_MUTED),
        };

        let white_avatar = if game.white_username.eq_ignore_ascii_case(fetched_user) {
            self.dashboard.avatar.clone()
        } else {
            None
        };
        let black_avatar = if game.black_username.eq_ignore_ascii_case(fetched_user) {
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
                    .map(|entry| {
                        entry.as_ref().map(|a| super::panels::compressed_eval_unit(a))
                    })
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
        let show_analyze_cta =
            game.is_supported() && !analysis_state.is_some_and(|s| s.completed);

        let mut card = div()
            .flex_1()
            .min_w(px(360.0))
            .p_5()
            .rounded_xl()
            .bg(rgb(theme::CARD_BG))
            .border_1()
            .border_color(rgb(theme::CARD_BORDER))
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
                        &game.white_username,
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
                        &game.black_username,
                        game.black_rating,
                        black_accuracy,
                        black_avatar,
                        game.white_won == Some(false),
                        true,
                    )),
            );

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
                                let mut axis = div()
                                    .ml(px(44.0))
                                    .relative()
                                    .h(px(14.0));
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
                        &game.white_username,
                        &white_counts,
                        game.white_won == Some(true),
                    ))
                    .child(player_error_card(
                        &game.black_username,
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

#[derive(Clone, Copy)]
enum RatingIcon {
    Bullet,
    Blitz,
    Rapid,
}

fn rating_tile(label: &'static str, rating: Option<u32>, icon: RatingIcon) -> impl IntoElement {
    let icon_color = match icon {
        RatingIcon::Bullet => 0xc79b22,
        RatingIcon::Blitz => 0xd9732a,
        RatingIcon::Rapid => 0x3b8a36,
    };
    let icon_canvas = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let cx = bounds.origin.x.as_f32() + bounds.size.width.as_f32() / 2.0;
            let cy = bounds.origin.y.as_f32() + bounds.size.height.as_f32() / 2.0;
            match icon {
                RatingIcon::Bullet => {
                    let mut p = PathBuilder::fill();
                    p.add_polygon(
                        &[
                            point(px(cx + 1.5), px(cy - 6.5)),
                            point(px(cx - 4.0), px(cy + 0.5)),
                            point(px(cx - 0.5), px(cy + 0.5)),
                            point(px(cx - 1.5), px(cy + 6.5)),
                            point(px(cx + 4.0), px(cy - 0.5)),
                            point(px(cx + 0.5), px(cy - 0.5)),
                        ],
                        true,
                    );
                    if let Ok(path) = p.build() {
                        window.paint_path(path, rgba(icon_color << 8 | 0xff));
                    }
                }
                RatingIcon::Blitz => {
                    let mut p = PathBuilder::fill();
                    p.add_polygon(
                        &[
                            point(px(cx), px(cy - 6.5)),
                            point(px(cx + 4.8), px(cy + 0.5)),
                            point(px(cx + 3.2), px(cy + 5.5)),
                            point(px(cx), px(cy + 6.8)),
                            point(px(cx - 3.2), px(cy + 5.5)),
                            point(px(cx - 4.8), px(cy + 0.5)),
                        ],
                        true,
                    );
                    if let Ok(path) = p.build() {
                        window.paint_path(path, rgba(icon_color << 8 | 0xff));
                    }
                }
                RatingIcon::Rapid => {
                    let mut ring = PathBuilder::stroke(px(1.8));
                    let pts: Vec<_> = (0..16)
                        .map(|i| {
                            let a = std::f32::consts::TAU * i as f32 / 16.0;
                            point(px(cx + a.cos() * 5.2), px(cy + a.sin() * 5.2))
                        })
                        .collect();
                    ring.add_polygon(&pts, true);
                    if let Ok(path) = ring.build() {
                        window.paint_path(path, rgba(icon_color << 8 | 0xff));
                    }
                    let mut hand = PathBuilder::stroke(px(1.6));
                    hand.move_to(point(px(cx), px(cy)));
                    hand.line_to(point(px(cx), px(cy - 3.2)));
                    hand.move_to(point(px(cx), px(cy)));
                    hand.line_to(point(px(cx + 2.6), px(cy + 1.0)));
                    if let Ok(path) = hand.build() {
                        window.paint_path(path, rgba(icon_color << 8 | 0xff));
                    }
                }
            }
        },
    )
    .w(px(16.0))
    .h(px(16.0));

    div()
        .flex_1()
        .min_w(px(110.0))
        .max_w(px(180.0))
        .px_4()
        .py_3()
        .rounded_xl()
        .bg(rgb(theme::RATING_TILE_BG))
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(icon_canvas)
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(label),
                ),
        )
        .child(
            div()
                .text_2xl()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgb(theme::TEXT_PRIMARY))
                .child(rating.map_or_else(|| "—".into(), |r| r.to_string())),
        )
}

fn matchup_player_block(
    username: &str,
    rating: Option<u32>,
    accuracy: Option<f64>,
    avatar: Option<Arc<Image>>,
    won: bool,
    align_right: bool,
) -> impl IntoElement {
    let avatar_el = if let Some(image) = avatar {
        img(image)
            .flex_shrink_0()
            .w(px(46.0))
            .h(px(46.0))
            .rounded_lg()
            .into_any_element()
    } else {
        let initial = username
            .chars()
            .next()
            .unwrap_or('?')
            .to_ascii_uppercase()
            .to_string();
        div()
            .flex_shrink_0()
            .w(px(46.0))
            .h(px(46.0))
            .rounded_lg()
            .bg(rgb(theme::SAGE_SOFT))
            .flex()
            .items_center()
            .justify_center()
            .text_base()
            .font_weight(gpui::FontWeight::BOLD)
            .text_color(rgb(theme::ACCENT))
            .child(initial)
            .into_any_element()
    };

    let name_line = if won {
        format!("{} ♛", format_player_with_rating(username, rating))
    } else {
        format_player_with_rating(username, rating)
    };
    let acc_line = match accuracy {
        Some(value) => format!("Accuracy (est.)  {value:.1}%"),
        None => "—".into(),
    };

    let text_col = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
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
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(if accuracy.is_some() {
                    theme::ACCENT
                } else {
                    theme::TEXT_MUTED
                }))
                .truncate()
                .child(acc_line),
        );

    if align_right {
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .justify_end()
            .gap_3()
            .child(text_col.items_end())
            .child(avatar_el)
    } else {
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .gap_3()
            .child(avatar_el)
            .child(text_col)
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
    let active = mode == current;
    div()
        .id(SharedString::from(format!("dash-graph-mode-{label}")))
        .px_3()
        .py(px(3.0))
        .rounded_full()
        .bg(rgb(if active {
            theme::ACCENT
        } else {
            theme::SURFACE_MUTED
        }))
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(if active {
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
    analyses: &[Option<engine::Analysis>],
) -> (PlayerErrorCounts, PlayerErrorCounts) {
    let assessments = move_labels::assess_game(&game.moves, &game.positions, analyses);
    let mut white = PlayerErrorCounts::default();
    let mut black = PlayerErrorCounts::default();
    for (ply, assessment) in assessments.into_iter().enumerate() {
        let Some(assessment) = assessment else {
            continue;
        };
        let target = match game.positions[ply].side_to_move() {
            Color::White => &mut white,
            Color::Black => &mut black,
        };
        match assessment.label {
            MoveLabel::Inaccuracy => target.inaccuracies += 1,
            MoveLabel::Mistake => target.mistakes += 1,
            MoveLabel::Blunder => target.blunders += 1,
            _ => {}
        }
    }
    (white, black)
}

fn collect_error_marks(
    game: &Game,
    analyses: &[Option<engine::Analysis>],
) -> Vec<(usize, Option<u32>)> {
    let assessments = move_labels::assess_game(&game.moves, &game.positions, analyses);
    assessments
        .into_iter()
        .enumerate()
        .filter_map(|(index, assessment)| {
            let label = assessment?.label;
            matches!(
                label,
                MoveLabel::Inaccuracy | MoveLabel::Mistake | MoveLabel::Blunder
            )
            .then_some((index + 1, Some(move_label_square_color(label))))
        })
        .collect()
}
