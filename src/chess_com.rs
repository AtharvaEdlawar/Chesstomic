use serde::{Deserialize, Serialize};
use std::{path::PathBuf, time::Duration};

const API_BASE: &str = "https://api.chess.com/pub/player";
const USER_AGENT: &str = "ChessTomic/0.1 (local desktop chess review app)";
const MAX_GAMES: usize = 10;
const MAX_ARCHIVES_TO_SCAN: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerProfile {
    pub username: String,
    pub name: Option<String>,
    pub country_code: Option<String>,
    pub country_name: Option<String>,
    pub avatar_url: Option<String>,
    pub bullet: Option<u32>,
    pub blitz: Option<u32>,
    pub rapid: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashboardSettings {
    #[serde(default)]
    pub home_username: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentGame {
    pub id: String,
    pub white_username: String,
    pub white_rating: Option<u32>,
    pub black_username: String,
    pub black_rating: Option<u32>,
    /// Display result: "1-0", "0-1", "½-½", or "*"
    pub result_label: String,
    pub white_won: Option<bool>,
    pub time_class: String,
    pub time_control_display: String,
    pub date_display: String,
    #[serde(default)]
    pub end_time: Option<i64>,
    pub rules: String,
    pub pgn: Option<String>,
    pub url: Option<String>,
}

impl RecentGame {
    pub fn is_supported(&self) -> bool {
        self.rules.eq_ignore_ascii_case("chess") && self.pgn.as_deref().is_some_and(|p| !p.trim().is_empty())
    }

    pub fn unsupported_reason(&self) -> Option<String> {
        if !self.rules.eq_ignore_ascii_case("chess") {
            Some(format!("Unsupported variant ({})", self.rules))
        } else if self.pgn.as_deref().is_none_or(|p| p.trim().is_empty()) {
            Some("No PGN available".into())
        } else {
            None
        }
    }

    pub fn belongs_to_player(&self, username: &str) -> bool {
        !username.trim().is_empty()
            && (self.white_username.eq_ignore_ascii_case(username)
                || self.black_username.eq_ignore_ascii_case(username))
    }

    pub fn color_for_player(&self, username: &str) -> Option<chess::Color> {
        if self.white_username.eq_ignore_ascii_case(username) {
            Some(chess::Color::White)
        } else if self.black_username.eq_ignore_ascii_case(username) {
            Some(chess::Color::Black)
        } else {
            None
        }
    }

    /// Result from the perspective of `username`: "Win", "Loss", "Draw", or "*".
    pub fn result_for_player(&self, username: &str) -> &'static str {
        let Some(side) = self.color_for_player(username) else {
            return "*";
        };
        if self.result_label == "½-½" {
            return "Draw";
        }
        match self.white_won {
            Some(true) => {
                if side == chess::Color::White {
                    "Win"
                } else {
                    "Loss"
                }
            }
            Some(false) => {
                if side == chess::Color::Black {
                    "Win"
                } else {
                    "Loss"
                }
            }
            None => "*",
        }
    }
}

#[derive(Clone, Debug)]
pub struct DashboardPayload {
    pub profile: PlayerProfile,
    pub games: Vec<RecentGame>,
    pub avatar_bytes: Option<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    InvalidUsername(String),
    NotFound(String),
    RateLimited,
    Network(String),
    Parse(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidUsername(msg) => write!(f, "{msg}"),
            Self::NotFound(user) => write!(f, "Chess.com user '{user}' was not found."),
            Self::RateLimited => write!(f, "Chess.com rate limit reached. Please wait a moment and try again."),
            Self::Network(msg) => write!(f, "Could not reach Chess.com: {msg}"),
            Self::Parse(msg) => write!(f, "Unexpected response from Chess.com: {msg}"),
        }
    }
}

pub fn validate_username(raw: &str) -> Result<String, FetchError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(FetchError::InvalidUsername(
            "Enter a Chess.com username first.".into(),
        ));
    }
    if trimmed.len() > 50 {
        return Err(FetchError::InvalidUsername(
            "Username is too long.".into(),
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(FetchError::InvalidUsername(
            "Usernames can only contain letters, numbers, '-' and '_'.".into(),
        ));
    }
    Ok(trimmed.to_ascii_lowercase())
}

pub fn fetch_player_dashboard(raw_username: &str) -> Result<DashboardPayload, FetchError> {
    let slug = validate_username(raw_username)?;
    let tls = ureq::native_tls::TlsConnector::new()
        .map_err(|err| FetchError::Network(format!("TLS initialization failed: {err}")))?;
    let agent = ureq::AgentBuilder::new()
        .tls_connector(std::sync::Arc::new(tls))
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(20))
        .user_agent(USER_AGENT)
        .build();

    let profile_url = format!("{API_BASE}/{slug}");
    let raw_profile: ApiProfile = get_json(&agent, &profile_url, &slug)?;

    let stats_url = format!("{API_BASE}/{slug}/stats");
    let raw_stats: ApiStats = get_json(&agent, &stats_url, &slug).unwrap_or_default();

    let country_code = raw_profile
        .country
        .as_deref()
        .and_then(|url| url.trim_end_matches('/').rsplit('/').next())
        .filter(|code| !code.is_empty())
        .map(|code| code.to_ascii_uppercase());
    let country_name = country_code.as_deref().map(country_display_name);

    let profile = PlayerProfile {
        username: raw_profile.username,
        name: raw_profile.name.filter(|s| !s.trim().is_empty()),
        country_code,
        country_name,
        avatar_url: raw_profile.avatar.filter(|s| !s.trim().is_empty()),
        bullet: raw_stats
            .chess_bullet
            .and_then(|c| c.last)
            .map(|r| r.rating),
        blitz: raw_stats.chess_blitz.and_then(|c| c.last).map(|r| r.rating),
        rapid: raw_stats.chess_rapid.and_then(|c| c.last).map(|r| r.rating),
    };

    let archives_url = format!("{API_BASE}/{slug}/games/archives");
    let archives: ApiArchives = get_json(&agent, &archives_url, &slug)?;

    let mut games = Vec::with_capacity(MAX_GAMES);
    for archive_url in archives.archives.iter().rev().take(MAX_ARCHIVES_TO_SCAN) {
        if games.len() >= MAX_GAMES {
            break;
        }
        let monthly: ApiMonthlyGames = match get_json(&agent, archive_url, &slug) {
            Ok(data) => data,
            Err(FetchError::RateLimited) => return Err(FetchError::RateLimited),
            Err(_) => continue,
        };
        for raw_game in monthly.games.into_iter().rev() {
            games.push(convert_game(raw_game, games.len()));
            if games.len() >= MAX_GAMES {
                break;
            }
        }
    }

    let avatar_bytes = profile
        .avatar_url
        .as_deref()
        .and_then(|url| fetch_bytes(&agent, url).ok());

    Ok(DashboardPayload {
        profile,
        games,
        avatar_bytes,
    })
}

fn get_json<T: for<'de> Deserialize<'de>>(
    agent: &ureq::Agent,
    url: &str,
    username: &str,
) -> Result<T, FetchError> {
    let response = match agent.get(url).call() {
        Ok(resp) => resp,
        Err(ureq::Error::Status(404, _)) => {
            return Err(FetchError::NotFound(username.to_string()));
        }
        Err(ureq::Error::Status(429, _)) => return Err(FetchError::RateLimited),
        Err(ureq::Error::Status(code, _)) => {
            return Err(FetchError::Network(format!("HTTP {code}")));
        }
        Err(ureq::Error::Transport(err)) => {
            return Err(FetchError::Network(err.to_string()));
        }
    };
    response
        .into_json::<T>()
        .map_err(|err| FetchError::Parse(err.to_string()))
}

fn fetch_bytes(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, FetchError> {
    use std::io::Read;
    let resp = agent
        .get(url)
        .call()
        .map_err(|err| FetchError::Network(err.to_string()))?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(2 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|err| FetchError::Network(err.to_string()))?;
    Ok(bytes)
}

#[derive(Deserialize)]
struct ApiProfile {
    username: String,
    name: Option<String>,
    country: Option<String>,
    avatar: Option<String>,
}

#[derive(Default, Deserialize)]
struct ApiStats {
    chess_bullet: Option<ApiRatingCategory>,
    chess_blitz: Option<ApiRatingCategory>,
    chess_rapid: Option<ApiRatingCategory>,
}

#[derive(Deserialize)]
struct ApiRatingCategory {
    last: Option<ApiRatingRecord>,
}

#[derive(Deserialize)]
struct ApiRatingRecord {
    rating: u32,
}

#[derive(Deserialize)]
struct ApiArchives {
    #[serde(default)]
    archives: Vec<String>,
}

#[derive(Deserialize)]
struct ApiMonthlyGames {
    #[serde(default)]
    games: Vec<ApiGame>,
}

#[derive(Deserialize)]
struct ApiGame {
    url: Option<String>,
    pgn: Option<String>,
    time_control: Option<String>,
    time_class: Option<String>,
    end_time: Option<i64>,
    rules: Option<String>,
    white: ApiPlayer,
    black: ApiPlayer,
}

#[derive(Deserialize)]
struct ApiPlayer {
    username: String,
    rating: Option<u32>,
    result: Option<String>,
}

fn convert_game(raw: ApiGame, fallback_idx: usize) -> RecentGame {
    let white_result = raw.white.result.as_deref().unwrap_or("");
    let black_result = raw.black.result.as_deref().unwrap_or("");
    let (result_label, white_won) = match (white_result, black_result) {
        ("win", _) => ("1-0".into(), Some(true)),
        (_, "win") => ("0-1".into(), Some(false)),
        ("agreed" | "repetition" | "stalemate" | "insufficient" | "50move" | "timevsinsufficient", _)
        | (_, "agreed" | "repetition" | "stalemate" | "insufficient" | "50move" | "timevsinsufficient") => {
            ("½-½".into(), None)
        }
        _ => ("*".into(), None),
    };
    let time_class = raw
        .time_class
        .as_deref()
        .map(capitalize)
        .unwrap_or_else(|| "Chess".into());
    let tc = raw
        .time_control
        .as_deref()
        .map(format_time_control)
        .unwrap_or_default();
    let time_control_display = if tc.is_empty() {
        time_class.clone()
    } else {
        format!("{time_class} {tc}")
    };
    let date_display = raw
        .end_time
        .map(format_unix_date)
        .unwrap_or_else(|| "—".into());
    let id = raw
        .url
        .clone()
        .unwrap_or_else(|| format!("game-{fallback_idx}-{}", raw.end_time.unwrap_or(0)));
    RecentGame {
        id,
        white_username: raw.white.username,
        white_rating: raw.white.rating,
        black_username: raw.black.username,
        black_rating: raw.black.rating,
        result_label,
        white_won,
        time_class,
        time_control_display,
        date_display,
        end_time: raw.end_time,
        rules: raw.rules.unwrap_or_else(|| "chess".into()),
        pgn: raw.pgn,
        url: raw.url,
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
    }
}

pub fn format_time_control(raw: &str) -> String {
    if let Some((num, denom)) = raw.split_once('/') {
        if let (Ok(n), Ok(d)) = (num.parse::<u32>(), denom.parse::<u32>()) {
            let days = d / 86_400;
            if days > 0 && d % 86_400 == 0 {
                return if n == 1 && days == 1 {
                    "1d".into()
                } else {
                    format!("{days}d")
                };
            }
        }
        return raw.to_string();
    }
    if let Some((base, inc)) = raw.split_once('+') {
        if let (Ok(base_s), Ok(inc_s)) = (base.parse::<u32>(), inc.parse::<u32>()) {
            return if base_s >= 60 && base_s % 60 == 0 {
                format!("{}+{inc_s}", base_s / 60)
            } else {
                format!("{base_s}s+{inc_s}")
            };
        }
        return raw.to_string();
    }
    if let Ok(base_s) = raw.parse::<u32>() {
        return if base_s >= 60 && base_s % 60 == 0 {
            format!("{}+0", base_s / 60)
        } else {
            format!("{base_s}s")
        };
    }
    raw.to_string()
}

/// Converts a Unix timestamp (seconds) into e.g. "Dec 27, 2026".
pub fn format_unix_date(timestamp_secs: i64) -> String {
    let days = timestamp_secs.div_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month_name = MONTHS.get((month as usize).saturating_sub(1)).copied().unwrap_or("Jan");
    format!("{month_name} {day}, {year}")
}

/// Howard Hinnant's civil-from-days algorithm (Gregorian calendar).
fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

fn country_display_name(code: &str) -> String {
    match code {
        "US" => "United States",
        "IN" => "India",
        "GB" | "XE" => "United Kingdom",
        "CA" => "Canada",
        "DE" => "Germany",
        "FR" => "France",
        "ES" => "Spain",
        "IT" => "Italy",
        "NL" => "Netherlands",
        "NO" => "Norway",
        "SE" => "Sweden",
        "PL" => "Poland",
        "RU" => "Russia",
        "UA" => "Ukraine",
        "BR" => "Brazil",
        "AR" => "Argentina",
        "MX" => "Mexico",
        "AU" => "Australia",
        "NZ" => "New Zealand",
        "CN" => "China",
        "JP" => "Japan",
        "KR" => "South Korea",
        "PH" => "Philippines",
        "ID" => "Indonesia",
        "TR" => "Turkey",
        "HU" => "Hungary",
        "CZ" => "Czechia",
        "AT" => "Austria",
        "CH" => "Switzerland",
        "BE" => "Belgium",
        "DK" => "Denmark",
        "FI" => "Finland",
        "PT" => "Portugal",
        "GR" => "Greece",
        "RO" => "Romania",
        "IL" => "Israel",
        "EG" => "Egypt",
        "ZA" => "South Africa",
        "SG" => "Singapore",
        "VN" => "Vietnam",
        "AM" => "Armenia",
        "AZ" => "Azerbaijan",
        "GE" => "Georgia",
        "UZ" => "Uzbekistan",
        "KZ" => "Kazakhstan",
        "IR" => "Iran",
        "PK" => "Pakistan",
        "BD" => "Bangladesh",
        "XX" => "International",
        other => return other.to_string(),
    }
    .to_string()
}

pub fn detect_image_format(bytes: &[u8]) -> gpui::ImageFormat {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        gpui::ImageFormat::Png
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        gpui::ImageFormat::Jpeg
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        gpui::ImageFormat::Webp
    } else if bytes.starts_with(b"GIF8") {
        gpui::ImageFormat::Gif
    } else {
        gpui::ImageFormat::Png
    }
}

fn settings_path() -> Option<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))?;
    Some(root.join("ChessTomic").join("dashboard_settings.json"))
}

pub fn load_dashboard_settings() -> DashboardSettings {
    let Some(path) = settings_path() else {
        return DashboardSettings::default();
    };
    let Ok(bytes) = std::fs::read(path) else {
        return DashboardSettings::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_dashboard_settings(settings: &DashboardSettings) {
    let Some(path) = settings_path() else {
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let Ok(json) = serde_json::to_vec_pretty(settings) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(tmp, path);
    }
}

fn saved_games_path() -> Option<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))?;
    Some(root.join("ChessTomic").join("saved_games.json"))
}

pub fn load_saved_games() -> Vec<RecentGame> {
    let Some(path) = saved_games_path() else {
        return Vec::new();
    };
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_games(games: &[RecentGame]) {
    let Some(path) = saved_games_path() else {
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let Ok(json) = serde_json::to_vec_pretty(games) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(tmp, path);
    }
}

/// Inserts incoming games that aren't already in `existing` (deduplicated by `id`),
/// placing newest incoming games first. Also backfills `end_time` (and missing `pgn`/`url`)
/// for matching older saved games. Returns `(newly_added_count, updated_existing)`.
pub fn merge_saved_games(existing: &mut Vec<RecentGame>, incoming: &[RecentGame]) -> (usize, bool) {
    let mut added = Vec::new();
    let mut updated = false;
    for game in incoming {
        if let Some(old) = existing.iter_mut().find(|g| g.id == game.id) {
            if old.end_time.is_none() && game.end_time.is_some() {
                old.end_time = game.end_time;
                updated = true;
            }
            if old.pgn.is_none() && game.pgn.is_some() {
                old.pgn = game.pgn.clone();
                updated = true;
            }
            if old.url.is_none() && game.url.is_some() {
                old.url = game.url.clone();
                updated = true;
            }
        } else if !added.iter().any(|g: &RecentGame| g.id == game.id) {
            added.push(game.clone());
        }
    }
    let count = added.len();
    if count > 0 {
        added.append(existing);
        *existing = added;
    }
    (count, updated)
}

#[cfg(test)]
mod tests {
    use super::{
        ApiGame, ApiPlayer, RecentGame, convert_game, format_time_control, format_unix_date,
        merge_saved_games, validate_username,
    };

    #[test]
    fn merge_saved_games_deduplicates_prepends_and_backfills_end_time() {
        let mk = |id: &str, end_time: Option<i64>| RecentGame {
            id: id.into(),
            white_username: "Alice".into(),
            white_rating: Some(1500),
            black_username: "Bob".into(),
            black_rating: Some(1400),
            result_label: "1-0".into(),
            white_won: Some(true),
            time_class: "Blitz".into(),
            time_control_display: "Blitz 3+0".into(),
            date_display: "Dec 31, 2026".into(),
            end_time,
            rules: "chess".into(),
            pgn: Some("1. e4 e5".into()),
            url: Some(id.into()),
        };
        let mut saved = vec![mk("g1", None), mk("g2", Some(100))];
        let (added, updated) = merge_saved_games(
            &mut saved,
            &[mk("g3", Some(300)), mk("g1", Some(200)), mk("g3", Some(300))],
        );
        assert_eq!(added, 1);
        assert!(updated);
        let ids: Vec<&str> = saved.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, vec!["g3", "g1", "g2"]);
        assert_eq!(saved[1].end_time, Some(200));
    }

    #[test]
    fn legacy_saved_game_json_without_end_time_deserializes_and_computes_perspective() {
        let raw = r#"{
            "id": "g-legacy",
            "white_username": "Alice",
            "white_rating": 1500,
            "black_username": "Bob",
            "black_rating": 1400,
            "result_label": "0-1",
            "white_won": false,
            "time_class": "Rapid",
            "time_control_display": "Rapid 10+0",
            "date_display": "Dec 20, 2026",
            "rules": "chess",
            "pgn": "1. e4 e5",
            "url": null
        }"#;
        let g: RecentGame = serde_json::from_str(raw).unwrap();
        assert_eq!(g.end_time, None);
        assert!(g.belongs_to_player("alice"));
        assert!(g.belongs_to_player("BOB"));
        assert!(!g.belongs_to_player("charlie"));
        assert_eq!(g.result_for_player("alice"), "Loss");
        assert_eq!(g.result_for_player("bob"), "Win");
        assert_eq!(g.color_for_player("alice"), Some(chess::Color::White));
        assert_eq!(g.color_for_player("bob"), Some(chess::Color::Black));
    }

    #[test]
    fn validates_chess_com_usernames() {
        assert_eq!(validate_username("  Hikaru ").unwrap(), "hikaru");
        assert_eq!(validate_username("GM_User-1").unwrap(), "gm_user-1");
        assert!(validate_username("   ").is_err());
        assert!(validate_username("bad/name").is_err());
        assert!(validate_username("user name").is_err());
    }

    #[test]
    fn formats_time_controls_and_dates() {
        assert_eq!(format_time_control("180"), "3+0");
        assert_eq!(format_time_control("600+5"), "10+5");
        assert_eq!(format_time_control("60+1"), "1+1");
        assert_eq!(format_time_control("1/86400"), "1d");
        assert_eq!(format_time_control("1/259200"), "3d");
        assert_eq!(format_unix_date(1_766_836_800), "Dec 27, 2025");
        assert_eq!(format_unix_date(0), "Jan 1, 1970");
    }

    #[test]
    fn marks_non_chess_variants_as_unsupported() {
        let game = convert_game(
            ApiGame {
                url: Some("https://chess.com/game/1".into()),
                pgn: Some("1. e4 e5".into()),
                time_control: Some("180".into()),
                time_class: Some("blitz".into()),
                end_time: Some(1_766_836_800),
                rules: Some("chess960".into()),
                white: ApiPlayer {
                    username: "a".into(),
                    rating: Some(1500),
                    result: Some("win".into()),
                },
                black: ApiPlayer {
                    username: "b".into(),
                    rating: Some(1400),
                    result: Some("resigned".into()),
                },
            },
            0,
        );
        assert!(!game.is_supported());
        assert!(game.unsupported_reason().unwrap().contains("chess960"));
        assert_eq!(game.result_label, "1-0");
        assert_eq!(game.white_won, Some(true));
    }

    #[test]
    #[ignore = "hits live Chess.com public API"]
    fn fetch_real_hikaru_profile_and_games() {
        let payload = super::fetch_player_dashboard("hikaru").expect("fetch hikaru from Chess.com");
        assert_eq!(payload.profile.username.to_ascii_lowercase(), "hikaru");
        assert!(payload.profile.country_code.is_some());
        assert!(payload.profile.blitz.is_some() || payload.profile.bullet.is_some());
        assert!(!payload.games.is_empty());
        assert!(payload.games.len() <= 10);
        println!(
            "Fetched {} ({:?}) - country: {:?}, avatar bytes: {}, bullet={:?}, blitz={:?}, rapid={:?}, games={}",
            payload.profile.username,
            payload.profile.name,
            payload.profile.country_name,
            payload.avatar_bytes.as_ref().map_or(0, Vec::len),
            payload.profile.bullet,
            payload.profile.blitz,
            payload.profile.rapid,
            payload.games.len()
        );
        for (i, g) in payload.games.iter().take(3).enumerate() {
            println!(
                "  #{}: {} ({:?}) vs {} ({:?}) | {} | {} | {} | supported={}",
                i + 1,
                g.white_username,
                g.white_rating,
                g.black_username,
                g.black_rating,
                g.result_label,
                g.time_control_display,
                g.date_display,
                g.is_supported()
            );
            if g.is_supported() {
                let pgn = g.pgn.as_deref().unwrap();
                let parsed = crate::game::Game::parse_pgn(pgn)
                    .expect("fetched Chess.com game PGN should parse");
                assert!(!parsed.moves.is_empty());
            }
        }

        // Also test invalid/nonexistent user handling.
        let missing = super::fetch_player_dashboard("this_user_definitely_does_not_exist_99887766");
        assert!(matches!(missing, Err(super::FetchError::NotFound(_))));
    }
}
