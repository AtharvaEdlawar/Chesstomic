use super::ReviewApp;
use crate::game::Game;
use gpui::Context;
use rfd::FileDialog;
use std::path::PathBuf;

impl ReviewApp {
    pub(super) fn open_pgn(&mut self, cx: &mut Context<Self>) {
        let Some(path) = FileDialog::new()
            .add_filter("PGN files", &["pgn", "txt"])
            .pick_file()
        else {
            return;
        };
        match read_pgn(&path) {
            Ok(text) => self.load_pgn_text(&text, Some(path), cx),
            Err(error) => {
                self.notice = error;
                self.notice_is_error = true;
                cx.notify();
            }
        }
    }

    pub(super) fn paste_pgn(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            self.notice = "Copy PGN text first, then choose Paste PGN.".into();
            self.notice_is_error = true;
            cx.notify();
            return;
        };
        self.load_pgn_text(&text, None, cx);
    }

    pub(super) fn load_pgn_text(
        &mut self,
        text: &str,
        path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        match Game::parse_pgn(text) {
            Ok(game) => {
                self.pending_promotion = None;
                self.arrows.clear();
                self.arrow_start = None;
                self.arrow_hover = None;
                let previous_eval = self.eval_at(self.current_ply);
                self.current_ply = 0;
                self.cancel_live_analysis();
                self.active_variation = None;
                self.variations = crate::variations::VariationTree::default();
                self.selected = None;
                self.game = game;
                self.pgn_path = path;
                self.pgn_loaded = true;
                self.review_mode = false;
                self.invalidate_analysis_run();
                let cached = super::analysis::load_cached_analysis(
                    &super::analysis::game_cache_key(&self.game),
                    self.game.positions.len(),
                );
                self.analysis = cached
                    .as_ref()
                    .map(|results| results.iter().cloned().map(Some).collect())
                    .unwrap_or_else(|| vec![None; self.game.positions.len()]);
                self.has_game_analysis = cached.is_some();
                self.accuracy = cached.as_ref().and_then(|results| {
                    super::analysis::calculate_game_accuracy(&self.game, results)
                });
                self.accuracy_depth = None;
                self.eval_transition_from = previous_eval;
                self.eval_transition_label = "--".into();
                self.eval_transition_id = self.eval_transition_id.wrapping_add(1);
                self.analysis_progress = None;
                self.analysis_error = None;
                self.notice = "PGN loaded".into();
                self.notice_is_error = false;
                if self.live_analysis_enabled {
                    self.start_live_analysis(cx);
                }
            }
            Err(error) => {
                self.notice = error;
                self.notice_is_error = true;
            }
        }
        cx.notify();
    }
}

fn read_pgn(path: &std::path::Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("Could not read PGN: {error}"))?;
    if let Some(utf8) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8(utf8.to_vec())
            .map_err(|error| format!("PGN is not valid UTF-8: {error}"));
    }
    if let Some(utf16) = bytes.strip_prefix(&[0xff, 0xfe]) {
        if utf16.len() % 2 != 0 {
            return Err("PGN has an incomplete UTF-16 character.".into());
        }
        let units = utf16
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
        return char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .map_err(|error| format!("Could not decode UTF-16 PGN: {error}"));
    }
    if let Some(utf16) = bytes.strip_prefix(&[0xfe, 0xff]) {
        if utf16.len() % 2 != 0 {
            return Err("PGN has an incomplete UTF-16 character.".into());
        }
        let units = utf16
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]));
        return char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .map_err(|error| format!("Could not decode UTF-16 PGN: {error}"));
    }
    String::from_utf8(bytes).map_err(|error| format!("PGN is not valid UTF-8: {error}"))
}
