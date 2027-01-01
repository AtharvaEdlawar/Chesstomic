use crate::game::Game;
use chess::{Board, ChessMove, Color, Piece, Square};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::OnceLock,
};

pub const CLEAN_RUNS_TO_COMPLETE: u8 = 2;
pub const AUTO_HINT_AFTER_MISSES: u8 = 2;

pub const POPULAR_OPENINGS: [&str; 6] = [
    "Italian Game",
    "Sicilian Defense",
    "French Defense",
    "Caro-Kann Defense",
    "Queen's Gambit",
    "Ruy Lopez",
];

/// Chooses the natural player side for an opening (Black for defences, White otherwise).
pub fn default_color_for_opening(family: &str) -> Color {
    let lower = family.to_ascii_lowercase();
    const BLACK_KEYWORDS: [&str; 17] = [
        "defense",
        "defence",
        "countergambit",
        "indian",
        "pirc",
        "caro-kann",
        "french",
        "sicilian",
        "scandinavian",
        "alekhine",
        "philidor",
        "petroff",
        "modern",
        "nimzo",
        "benoni",
        "slav",
        "dutch",
    ];
    if BLACK_KEYWORDS.iter().any(|kw| lower.contains(kw)) {
        Color::Black
    } else {
        Color::White
    }
}

const OPENINGS_A: &str = include_str!("../assets/openings/a.tsv");
const OPENINGS_B: &str = include_str!("../assets/openings/b.tsv");
const OPENINGS_C: &str = include_str!("../assets/openings/c.tsv");
const OPENINGS_D: &str = include_str!("../assets/openings/d.tsv");
const OPENINGS_E: &str = include_str!("../assets/openings/e.tsv");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrainerMode {
    Learn,
    Practice,
}

#[derive(Clone, Debug)]
pub struct OpeningLine {
    /// Stable ID derived from the exact UCI move path leading to the end of the line.
    pub id: String,
    pub eco: String,
    pub family: String,
    pub variation: String,
    pub full_name: String,
    pub moves: Vec<ChessMove>,
    pub san_moves: Vec<String>,
    pub positions: Vec<Board>,
}

/// A single move node in the merged opening tree.
/// Designed to be consumed directly by a future horizontal tree view.
#[allow(dead_code)] // Retained for the upcoming horizontal opening tree view.
#[derive(Clone, Debug)]
pub struct OpeningNode {
    /// Stable path-based ID (space-separated UCI moves from root; empty string for root).
    pub id: String,
    pub mv: Option<ChessMove>,
    pub san: String,
    pub parent: Option<usize>,
    pub children: BTreeMap<String, usize>,
    pub line_ids: Vec<String>,
    pub terminal_line_ids: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct OpeningTree {
    #[allow(dead_code)] // Retained for the upcoming horizontal opening tree view.
    pub nodes: Vec<OpeningNode>,
    pub lines: Vec<OpeningLine>,
    line_index_by_id: HashMap<String, usize>,
}

impl OpeningTree {
    pub fn load_bundled() -> &'static Self {
        static TREE: OnceLock<OpeningTree> = OnceLock::new();
        TREE.get_or_init(|| {
            let sources = [OPENINGS_A, OPENINGS_B, OPENINGS_C, OPENINGS_D, OPENINGS_E];
            let mut raw = Vec::new();
            for src in sources {
                raw.extend(parse_openings_tsv(src));
            }
            Self::from_lines(raw)
        })
    }

    pub fn from_lines(mut lines: Vec<OpeningLine>) -> Self {
        // Deduplicate lines with identical move-path IDs, keeping the first entry deterministically.
        let mut seen = HashMap::<String, ()>::new();
        lines.retain(|line| seen.insert(line.id.clone(), ()).is_none());

        let mut nodes = vec![OpeningNode {
            id: String::new(),
            mv: None,
            san: String::new(),
            parent: None,
            children: BTreeMap::new(),
            line_ids: Vec::new(),
            terminal_line_ids: Vec::new(),
        }];

        let mut line_index_by_id = HashMap::with_capacity(lines.len());
        for (line_idx, line) in lines.iter().enumerate() {
            line_index_by_id.insert(line.id.clone(), line_idx);
            let mut cursor = 0usize;
            nodes[cursor].line_ids.push(line.id.clone());

            let mut path_parts: Vec<String> = Vec::with_capacity(line.moves.len());
            for (ply, &mv) in line.moves.iter().enumerate() {
                let uci = uci_move(&mv);
                path_parts.push(uci.clone());
                let next_idx = if let Some(&existing) = nodes[cursor].children.get(&uci) {
                    existing
                } else {
                    let node_id = path_parts.join(" ");
                    let new_idx = nodes.len();
                    nodes.push(OpeningNode {
                        id: node_id,
                        mv: Some(mv),
                        san: line.san_moves[ply].clone(),
                        parent: Some(cursor),
                        children: BTreeMap::new(),
                        line_ids: Vec::new(),
                        terminal_line_ids: Vec::new(),
                    });
                    nodes[cursor].children.insert(uci, new_idx);
                    new_idx
                };
                nodes[next_idx].line_ids.push(line.id.clone());
                cursor = next_idx;
            }
            nodes[cursor].terminal_line_ids.push(line.id.clone());
        }

        Self {
            nodes,
            lines,
            line_index_by_id,
        }
    }

    pub fn line_by_id(&self, id: &str) -> Option<&OpeningLine> {
        let &idx = self.line_index_by_id.get(id)?;
        self.lines.get(idx)
    }

    #[allow(dead_code)] // Retained for the upcoming horizontal opening tree view.
    pub fn node_by_path(&self, path_id: &str) -> Option<&OpeningNode> {
        if path_id.is_empty() {
            return self.nodes.first();
        }
        let mut cursor = 0usize;
        for uci in path_id.split_whitespace() {
            cursor = *self.nodes[cursor].children.get(uci)?;
        }
        self.nodes.get(cursor)
    }

    /// Returns lines matching `query`, grouped by opening family, then ordered by variation.
    pub fn grouped_families(&self, query: &str) -> Vec<(String, Vec<&OpeningLine>)> {
        let needle = query.trim().to_ascii_lowercase();
        let mut groups: BTreeMap<String, Vec<&OpeningLine>> = BTreeMap::new();
        for line in &self.lines {
            if !needle.is_empty()
                && !line.full_name.to_ascii_lowercase().contains(&needle)
                && !line.eco.to_ascii_lowercase().contains(&needle)
                && !line.family.to_ascii_lowercase().contains(&needle)
                && !line.variation.to_ascii_lowercase().contains(&needle)
            {
                continue;
            }
            groups.entry(line.family.clone()).or_default().push(line);
        }
        for list in groups.values_mut() {
            list.sort_by(|a, b| {
                a.variation
                    .cmp(&b.variation)
                    .then_with(|| a.eco.cmp(&b.eco))
                    .then_with(|| a.id.cmp(&b.id))
            });
        }
        groups.into_iter().collect()
    }

    /// Returns the lines belonging to `family`, sorted by variation/ECO/ID.
    pub fn lines_in_family(&self, family: &str) -> Vec<&OpeningLine> {
        let mut list: Vec<&OpeningLine> = self
            .lines
            .iter()
            .filter(|l| l.family == family)
            .collect();
        list.sort_by(|a, b| {
            a.variation
                .cmp(&b.variation)
                .then_with(|| a.eco.cmp(&b.eco))
                .then_with(|| a.id.cmp(&b.id))
        });
        list
    }

    /// Finds the next uncompleted line in `family` (after `after_id` if given),
    /// or falls back to the next line in order when every line is completed.
    pub fn next_line_in_family(
        &self,
        family: &str,
        after_id: Option<&str>,
        color: Color,
        progress: &ProgressStore,
    ) -> Option<&OpeningLine> {
        let lines = self.lines_in_family(family);
        if lines.is_empty() {
            return None;
        }
        let start = after_id
            .and_then(|id| lines.iter().position(|l| l.id == id))
            .map(|i| (i + 1) % lines.len())
            .unwrap_or(0);
        // Prefer the next uncompleted line starting from `start`.
        for offset in 0..lines.len() {
            let candidate = lines[(start + offset) % lines.len()];
            if !progress.is_completed(&candidate.id, color) {
                return Some(candidate);
            }
        }
        Some(lines[start])
    }

    /// Returns family matches for the Home search dropdown (matching name or ECO code).
    pub fn search_families(&self, query: &str, limit: usize) -> Vec<(String, String, usize)> {
        let needle = query.trim().to_ascii_lowercase();
        let mut groups: BTreeMap<String, (String, usize)> = BTreeMap::new();
        for line in &self.lines {
            let matches = needle.is_empty()
                || line.family.to_ascii_lowercase().contains(&needle)
                || line.variation.to_ascii_lowercase().contains(&needle)
                || line.full_name.to_ascii_lowercase().contains(&needle)
                || line.eco.to_ascii_lowercase().contains(&needle);
            if !matches {
                continue;
            }
            let entry = groups
                .entry(line.family.clone())
                .or_insert_with(|| (line.eco.clone(), 0));
            entry.1 += 1;
            if line.eco < entry.0 {
                entry.0 = line.eco.clone();
            }
        }
        let mut out: Vec<(String, String, usize)> = groups
            .into_iter()
            .map(|(fam, (eco, count))| (fam, eco, count))
            .collect();
        if !needle.is_empty() {
            out.sort_by_key(|(fam, eco, _)| {
                let fl = fam.to_ascii_lowercase();
                let el = eco.to_ascii_lowercase();
                if el == needle {
                    0
                } else if fl.starts_with(&needle) {
                    1
                } else if el.starts_with(&needle) {
                    2
                } else {
                    3
                }
            });
        }
        out.truncate(limit);
        out
    }

    /// Returns the next line after `current_id` in family/variation order (wrapping around).
    #[allow(dead_code)]
    pub fn next_line_id(&self, current_id: &str, query: &str) -> Option<String> {
        let flat: Vec<&OpeningLine> = self
            .grouped_families(query)
            .into_iter()
            .flat_map(|(_, lines)| lines)
            .collect();
        if flat.is_empty() {
            return None;
        }
        let pos = flat
            .iter()
            .position(|l| l.id == current_id)
            .map(|i| (i + 1) % flat.len())
            .unwrap_or(0);
        Some(flat[pos].id.clone())
    }
}

pub fn parse_openings_tsv(tsv: &str) -> Vec<OpeningLine> {
    let mut lines = Vec::new();
    for (row_idx, raw_line) in tsv.lines().enumerate() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let mut fields = line.splitn(3, '\t');
        let eco = fields.next().unwrap_or("").trim();
        let name = fields.next().unwrap_or("").trim();
        let pgn = fields.next().unwrap_or("").trim();
        if row_idx == 0 && eco.eq_ignore_ascii_case("eco") {
            continue;
        }
        if name.is_empty() || pgn.is_empty() {
            continue;
        }
        let Ok(parsed) = Game::parse_pgn(pgn) else {
            continue;
        };
        if parsed.moves.is_empty() {
            continue;
        }
        let (family, variation) = split_opening_name(name);
        let id = parsed
            .moves
            .iter()
            .map(uci_move)
            .collect::<Vec<_>>()
            .join(" ");
        lines.push(OpeningLine {
            id,
            eco: eco.to_string(),
            family,
            variation,
            full_name: name.to_string(),
            moves: parsed.moves,
            san_moves: parsed.san_moves,
            positions: parsed.positions,
        });
    }
    lines
}

fn split_opening_name(full_name: &str) -> (String, String) {
    match full_name.split_once(':') {
        Some((family, rest)) => {
            let fam = family.trim();
            let var = rest.trim();
            (
                fam.to_string(),
                if var.is_empty() {
                    "Main line".to_string()
                } else {
                    var.to_string()
                },
            )
        }
        None => (full_name.trim().to_string(), "Main line".to_string()),
    }
}

pub fn uci_move(mv: &ChessMove) -> String {
    let mut text = format!("{}{}", mv.get_source(), mv.get_dest());
    if let Some(promo) = mv.get_promotion() {
        text.push(match promo {
            Piece::Queen => 'q',
            Piece::Rook => 'r',
            Piece::Bishop => 'b',
            Piece::Knight => 'n',
            Piece::King | Piece::Pawn => unreachable!("only non-pawn pieces can promote"),
        });
    }
    text
}

// ---------------------------------------------------------------------------
// Progress persistence (per line + per color)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineProgress {
    pub clean_streak: u8,
    pub completed: bool,
    pub total_runs: u32,
    pub mistakes_total: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpeningFamilySummary {
    pub family: String,
    pub completed: usize,
    pub total: usize,
    pub preferred_color: Color,
    pub last_practiced_at: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressStore {
    #[serde(default)]
    entries: HashMap<String, LineProgress>,
    #[serde(default)]
    last_practiced: HashMap<String, u64>,
    #[serde(default)]
    preferred_colors: HashMap<String, char>,
}

fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl ProgressStore {
    fn key(line_id: &str, color: Color) -> String {
        let side = match color {
            Color::White => 'w',
            Color::Black => 'b',
        };
        format!("{line_id}|{side}")
    }

    pub fn get(&self, line_id: &str, color: Color) -> LineProgress {
        self.entries
            .get(&Self::key(line_id, color))
            .cloned()
            .unwrap_or_default()
    }

    pub fn is_completed(&self, line_id: &str, color: Color) -> bool {
        self.get(line_id, color).completed
    }

    pub fn preferred_color(&self, family: &str) -> Color {
        match self.preferred_colors.get(family).copied() {
            Some('w') => Color::White,
            Some('b') => Color::Black,
            _ => default_color_for_opening(family),
        }
    }

    pub fn set_preferred_color(&mut self, family: &str, color: Color) {
        let ch = match color {
            Color::White => 'w',
            Color::Black => 'b',
        };
        self.preferred_colors.insert(family.to_string(), ch);
    }

    pub fn touch_family(&mut self, family: &str, color: Color) {
        let now = unix_now_secs().max(
            self.last_practiced
                .values()
                .copied()
                .max()
                .unwrap_or(0)
                .saturating_add(1),
        );
        self.last_practiced.insert(family.to_string(), now);
        self.set_preferred_color(family, color);
    }

    /// Returns families that have been started (either via `last_practiced` or
    /// any saved line progress), sorted most recent first.
    pub fn started_families(&self, tree: &OpeningTree) -> Vec<OpeningFamilySummary> {
        let mut by_family: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        for line in &tree.lines {
            let color = self.preferred_color(&line.family);
            let slot = by_family.entry(line.family.clone()).or_insert((0, 0));
            slot.1 += 1;
            if self.is_completed(&line.id, color) {
                slot.0 += 1;
            }
        }
        let mut out = Vec::new();
        for (family, (completed, total)) in by_family {
            let ts = self.last_practiced.get(&family).copied().unwrap_or(0);
            let has_line_activity = ts > 0
                || tree
                    .lines_in_family(&family)
                    .iter()
                    .any(|l| {
                        self.get(&l.id, Color::White).total_runs > 0
                            || self.get(&l.id, Color::Black).total_runs > 0
                    });
            if has_line_activity {
                out.push(OpeningFamilySummary {
                    preferred_color: self.preferred_color(&family),
                    completed,
                    total,
                    last_practiced_at: ts,
                    family,
                });
            }
        }
        out.sort_by(|a, b| {
            b.last_practiced_at
                .cmp(&a.last_practiced_at)
                .then_with(|| a.family.cmp(&b.family))
        });
        out
    }

    pub fn record_practice_run(
        &mut self,
        line_id: &str,
        color: Color,
        mistakes: u32,
        used_hint: bool,
    ) -> LineProgress {
        let entry = self
            .entries
            .entry(Self::key(line_id, color))
            .or_default();
        entry.total_runs = entry.total_runs.saturating_add(1);
        entry.mistakes_total = entry.mistakes_total.saturating_add(mistakes);
        if mistakes == 0 && !used_hint {
            entry.clean_streak = entry.clean_streak.saturating_add(1);
            if entry.clean_streak >= CLEAN_RUNS_TO_COMPLETE {
                entry.completed = true;
            }
        } else {
            entry.clean_streak = 0;
        }
        entry.clone()
    }

    #[allow(dead_code)]
    pub fn completed_count_for(&self, color: Color) -> usize {
        let suffix = match color {
            Color::White => "|w",
            Color::Black => "|b",
        };
        self.entries
            .iter()
            .filter(|(k, v)| k.ends_with(suffix) && v.completed)
            .count()
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    pub fn load_from_disk() -> Self {
        let Some(path) = progress_file_path() else {
            return Self::default();
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::from_json(&text).unwrap_or_default()
    }

    pub fn save_to_disk(&self) {
        let Some(path) = progress_file_path() else {
            return;
        };
        let Some(parent) = path.parent() else {
            return;
        };
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
        let Ok(json) = self.to_json() else {
            return;
        };
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(tmp, path);
        }
    }
}

fn progress_file_path() -> Option<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))?;
    Some(root.join("ChessTomic").join("opening_progress.json"))
}

// ---------------------------------------------------------------------------
// Training session state machine (pure logic, no UI)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MoveCheckResult {
    Correct { mv: ChessMove },
    Wrong { expected_hint_available: bool },
    NotYourTurn,
    Finished,
}

#[derive(Clone, Debug)]
pub struct TrainerSession {
    pub line_id: Option<String>,
    pub player_color: Color,
    pub mode: TrainerMode,
    pub current_ply: usize,
    pub mistakes: u32,
    pub misses_on_current_move: u8,
    pub used_hint: bool,
    pub hint_visible: bool,
    pub run_recorded: bool,
    pub last_feedback: Option<String>,
    pub last_feedback_is_error: bool,
}

impl Default for TrainerSession {
    fn default() -> Self {
        Self {
            line_id: None,
            player_color: Color::White,
            mode: TrainerMode::Learn,
            current_ply: 0,
            mistakes: 0,
            misses_on_current_move: 0,
            used_hint: false,
            hint_visible: false,
            run_recorded: false,
            last_feedback: None,
            last_feedback_is_error: false,
        }
    }
}

impl TrainerSession {
    pub fn start_line(&mut self, line: &OpeningLine) {
        self.line_id = Some(line.id.clone());
        self.reset_run();
    }

    pub fn reset_run(&mut self) {
        self.current_ply = 0;
        self.mistakes = 0;
        self.misses_on_current_move = 0;
        self.used_hint = false;
        self.hint_visible = false;
        self.run_recorded = false;
        self.last_feedback = None;
        self.last_feedback_is_error = false;
    }

    pub fn current_board(&self, line: &OpeningLine) -> Board {
        line.positions
            .get(self.current_ply)
            .copied()
            .unwrap_or_else(Board::default)
    }

    pub fn expected_move(&self, line: &OpeningLine) -> Option<ChessMove> {
        line.moves.get(self.current_ply).copied()
    }

    pub fn is_finished(&self, line: &OpeningLine) -> bool {
        self.current_ply >= line.moves.len()
    }

    pub fn is_player_turn(&self, line: &OpeningLine) -> bool {
        !self.is_finished(line) && self.current_board(line).side_to_move() == self.player_color
    }

    /// Returns the arrow move to show (always in Learn mode; only after Hint in Practice mode).
    pub fn visible_hint_move(&self, line: &OpeningLine) -> Option<ChessMove> {
        if !self.is_player_turn(line) {
            return None;
        }
        match self.mode {
            TrainerMode::Learn => self.expected_move(line),
            TrainerMode::Practice => self.hint_visible.then(|| self.expected_move(line)).flatten(),
        }
    }

    pub fn reveal_hint(&mut self, line: &OpeningLine) -> Option<ChessMove> {
        if !self.is_player_turn(line) {
            return None;
        }
        self.used_hint = true;
        self.hint_visible = true;
        let mv = self.expected_move(line)?;
        if let Some(san) = line.san_moves.get(self.current_ply) {
            self.last_feedback = Some(format!("Hint: try {san}"));
            self.last_feedback_is_error = false;
        }
        Some(mv)
    }

    /// Checks a player's attempted move. Wrong moves are rejected and recorded as mistakes.
    pub fn check_player_move(
        &mut self,
        line: &OpeningLine,
        source: Square,
        destination: Square,
        promotion: Option<Piece>,
    ) -> MoveCheckResult {
        if self.is_finished(line) {
            return MoveCheckResult::Finished;
        }
        if !self.is_player_turn(line) {
            return MoveCheckResult::NotYourTurn;
        }
        let Some(expected) = self.expected_move(line) else {
            return MoveCheckResult::Finished;
        };
        let matches_promo = match (expected.get_promotion(), promotion) {
            (Some(exp), Some(got)) => exp == got,
            (Some(_), None) => true, // Allow click-to-move auto-match if promo picker omitted
            (None, _) => true,
        };
        if expected.get_source() == source && expected.get_dest() == destination && matches_promo {
            self.current_ply += 1;
            self.misses_on_current_move = 0;
            self.hint_visible = false;
            self.last_feedback = None;
            self.last_feedback_is_error = false;
            MoveCheckResult::Correct { mv: expected }
        } else {
            self.mistakes = self.mistakes.saturating_add(1);
            self.misses_on_current_move = self.misses_on_current_move.saturating_add(1);
            if self.mode == TrainerMode::Practice
                && self.misses_on_current_move >= AUTO_HINT_AFTER_MISSES
            {
                self.hint_visible = true;
                self.used_hint = true;
                self.last_feedback = Some("Follow the arrow".into());
            } else {
                self.last_feedback = Some("Try again".into());
            }
            self.last_feedback_is_error = true;
            MoveCheckResult::Wrong {
                expected_hint_available: self.mode == TrainerMode::Practice,
            }
        }
    }

    /// Plays the opponent's move automatically if it is currently the opponent's turn.
    pub fn advance_opponent_move(&mut self, line: &OpeningLine) -> Option<ChessMove> {
        if self.is_finished(line) {
            return None;
        }
        if self.current_board(line).side_to_move() == self.player_color {
            return None;
        }
        let mv = self.expected_move(line)?;
        self.current_ply += 1;
        self.hint_visible = false;
        Some(mv)
    }

    /// Records completion once a Practice run finishes all moves.
    pub fn maybe_record_completion(
        &mut self,
        line: &OpeningLine,
        store: &mut ProgressStore,
    ) -> Option<LineProgress> {
        if self.run_recorded || !self.is_finished(line) {
            return None;
        }
        self.run_recorded = true;
        if self.mode == TrainerMode::Practice {
            let clean = self.mistakes == 0 && !self.used_hint;
            let progress =
                store.record_practice_run(&line.id, self.player_color, self.mistakes, self.used_hint);
            self.last_feedback = Some(if progress.completed && clean {
                format!("Line completed! ({} clean runs)", progress.clean_streak.max(CLEAN_RUNS_TO_COMPLETE))
            } else if clean {
                format!(
                    "Clean run! {}/{} toward completion.",
                    progress.clean_streak, CLEAN_RUNS_TO_COMPLETE
                )
            } else if self.used_hint {
                "Finished with hint — streak reset. Try again without hints!".into()
            } else {
                format!(
                    "Finished with {} mistake{} — streak reset. Retry for a clean run!",
                    self.mistakes,
                    if self.mistakes == 1 { "" } else { "s" }
                )
            });
            self.last_feedback_is_error = false;
            Some(progress)
        } else {
            self.last_feedback = Some("Line complete! Switch to Practice mode to test yourself.".into());
            self.last_feedback_is_error = false;
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CLEAN_RUNS_TO_COMPLETE, MoveCheckResult, OpeningTree, ProgressStore, TrainerMode,
        TrainerSession, parse_openings_tsv,
    };
    use chess::{Color, Square};

    const SAMPLE_TSV: &str = "\
eco\tname\tpgn
C50\tItalian Game\t1. e4 e5 2. Nf3 Nc6 3. Bc4
C50\tItalian Game: Giuoco Piano\t1. e4 e5 2. Nf3 Nc6 3. Bc4 Bc5
C60\tRuy Lopez\t1. e4 e5 2. Nf3 Nc6 3. Bb5
BAD\tBroken Line\t1. e4 invalid
";

    #[test]
    fn parses_tsv_and_splits_family_and_variation() {
        let lines = parse_openings_tsv(SAMPLE_TSV);
        assert_eq!(lines.len(), 3); // header and malformed row skipped
        assert_eq!(lines[0].family, "Italian Game");
        assert_eq!(lines[0].variation, "Main line");
        assert_eq!(lines[1].family, "Italian Game");
        assert_eq!(lines[1].variation, "Giuoco Piano");
        assert_eq!(lines[2].eco, "C60");
        assert_eq!(lines[0].id, "e2e4 e7e5 g1f3 b8c6 f1c4");
    }

    #[test]
    fn merges_shared_prefixes_with_stable_path_ids() {
        let tree = OpeningTree::from_lines(parse_openings_tsv(SAMPLE_TSV));
        assert_eq!(tree.lines.len(), 3);

        // Shared prefix node 1. e4 e5 2. Nf3 Nc6 must appear once and cover all 3 lines.
        let shared = tree.node_by_path("e2e4 e7e5 g1f3 b8c6").expect("shared node exists");
        assert_eq!(shared.san, "Nc6");
        assert_eq!(shared.line_ids.len(), 3);
        assert_eq!(shared.children.len(), 2); // Bc4 and Bb5

        let italian_node = tree
            .node_by_path("e2e4 e7e5 g1f3 b8c6 f1c4")
            .expect("italian node exists");
        assert_eq!(italian_node.line_ids.len(), 2);
        assert_eq!(italian_node.terminal_line_ids.len(), 1);
    }

    #[test]
    fn move_checking_rejects_wrong_moves_and_auto_plays_opponent() {
        let tree = OpeningTree::from_lines(parse_openings_tsv(SAMPLE_TSV));
        let line = &tree.lines[0]; // Italian Game (5 plies)

        let mut session = TrainerSession {
            player_color: Color::White,
            mode: TrainerMode::Practice,
            ..Default::default()
        };
        session.start_line(line);

        // Wrong first move rejected; ply unchanged, mistake recorded.
        let wrong = session.check_player_move(line, Square::D2, Square::D4, None);
        assert!(matches!(wrong, MoveCheckResult::Wrong { .. }));
        assert_eq!(session.current_ply, 0);
        assert_eq!(session.mistakes, 1);

        // Retry with the right move (1. e4).
        let ok = session.check_player_move(line, Square::E2, Square::E4, None);
        assert!(matches!(ok, MoveCheckResult::Correct { .. }));
        assert_eq!(session.current_ply, 1);

        // Opponent plays 1... e5 automatically.
        let opp = session.advance_opponent_move(line);
        assert!(opp.is_some());
        assert_eq!(session.current_ply, 2);
    }

    #[test]
    fn black_color_auto_plays_whites_first_move() {
        let tree = OpeningTree::from_lines(parse_openings_tsv(SAMPLE_TSV));
        let line = &tree.lines[1]; // Giuoco Piano (6 plies)
        let mut session = TrainerSession {
            player_color: Color::Black,
            mode: TrainerMode::Learn,
            ..Default::default()
        };
        session.start_line(line);
        assert!(!session.is_player_turn(line));
        let first_opp = session.advance_opponent_move(line).unwrap();
        assert_eq!(first_opp.get_source(), Square::E2);
        assert_eq!(first_opp.get_dest(), Square::E4);
        assert!(session.is_player_turn(line));
    }

    #[test]
    fn completes_after_two_clean_practice_runs_per_color_and_resets_on_mistake_or_hint() {
        let tree = OpeningTree::from_lines(parse_openings_tsv(SAMPLE_TSV));
        let line = &tree.lines[0];
        let mut store = ProgressStore::default();

        // Run 1: clean -> streak 1, not completed.
        let p1 = store.record_practice_run(&line.id, Color::White, 0, false);
        assert_eq!(p1.clean_streak, 1);
        assert!(!p1.completed);

        // Run 2 with mistake -> streak reset to 0.
        let p2 = store.record_practice_run(&line.id, Color::White, 1, false);
        assert_eq!(p2.clean_streak, 0);
        assert!(!p2.completed);

        // Run 3: clean -> streak 1.
        let p3 = store.record_practice_run(&line.id, Color::White, 0, false);
        assert_eq!(p3.clean_streak, 1);

        // Run 4 with hint -> streak reset to 0.
        let p4 = store.record_practice_run(&line.id, Color::White, 0, true);
        assert_eq!(p4.clean_streak, 0);
        assert!(!p4.completed);

        // Two clean runs in a row -> completed for White, NOT Black.
        store.record_practice_run(&line.id, Color::White, 0, false);
        let done = store.record_practice_run(&line.id, Color::White, 0, false);
        assert_eq!(done.clean_streak, CLEAN_RUNS_TO_COMPLETE);
        assert!(done.completed);
        assert!(!store.is_completed(&line.id, Color::Black));

        // JSON persistence round-trip preserves exact state.
        let json = store.to_json().unwrap();
        let reloaded = ProgressStore::from_json(&json).unwrap();
        assert!(reloaded.is_completed(&line.id, Color::White));
        assert!(!reloaded.is_completed(&line.id, Color::Black));
        assert_eq!(reloaded.get(&line.id, Color::White).total_runs, 6);
    }

    #[test]
    fn bundled_openings_parse_and_group_cleanly() {
        let tree = OpeningTree::load_bundled();
        assert!(tree.lines.len() > 2000, "expected full lichess openings dataset");
        let italian = tree.grouped_families("Italian Game");
        assert!(!italian.is_empty());
    }

    #[test]
    fn picks_black_for_defences_and_white_otherwise() {
        assert_eq!(super::default_color_for_opening("Italian Game"), Color::White);
        assert_eq!(super::default_color_for_opening("Queen's Gambit"), Color::White);
        assert_eq!(super::default_color_for_opening("Sicilian Defense"), Color::Black);
        assert_eq!(super::default_color_for_opening("Caro-Kann Defense"), Color::Black);
        assert_eq!(super::default_color_for_opening("King's Indian Defense"), Color::Black);
    }

    #[test]
    fn shows_arrow_automatically_after_two_misses_in_practice() {
        let tree = OpeningTree::from_lines(parse_openings_tsv(SAMPLE_TSV));
        let line = &tree.lines[0];
        let mut session = TrainerSession {
            player_color: Color::White,
            mode: TrainerMode::Practice,
            ..Default::default()
        };
        session.start_line(line);
        assert!(session.visible_hint_move(line).is_none());

        session.check_player_move(line, Square::D2, Square::D4, None);
        assert_eq!(session.misses_on_current_move, 1);
        assert!(session.visible_hint_move(line).is_none());

        session.check_player_move(line, Square::C2, Square::C4, None);
        assert_eq!(session.misses_on_current_move, 2);
        assert!(session.visible_hint_move(line).is_some());
        assert!(session.used_hint);
    }

    #[test]
    fn started_families_sort_most_recent_first_and_load_legacy_json() {
        let tree = OpeningTree::from_lines(parse_openings_tsv(SAMPLE_TSV));
        let legacy = r#"{"entries":{"e2e4 e7e5 g1f3 b8c6 f1c4|w":{"clean_streak":2,"completed":true,"total_runs":2,"mistakes_total":0}}}"#;
        let mut store = ProgressStore::from_json(legacy).unwrap();
        let started = store.started_families(&tree);
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].family, "Italian Game");
        assert_eq!(started[0].completed, 1);

        store.touch_family("Ruy Lopez", Color::White);
        let started = store.started_families(&tree);
        assert_eq!(started.len(), 2);
        assert_eq!(started[0].family, "Ruy Lopez");
    }
}
