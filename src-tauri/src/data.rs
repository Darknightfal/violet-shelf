use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

const SCHEMA_VERSION: i64 = 18;

#[derive(Serialize)]
pub(crate) struct Event {
    timestamp: i64,
    app_id: i64,
    handed_off: bool,
}

pub(crate) fn connect(path: &Path) -> Result<Connection, String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut connection = crate::data_location::open_database(path, rusqlite::OpenFlags::default()).map_err(|error| error.to_string())?;
    connection.pragma_update(None, "foreign_keys", true).map_err(|error| error.to_string())?;
    migrate(&mut connection).map_err(|error| error.to_string())?;
    Ok(connection)
}

fn migrate(connection: &mut Connection) -> rusqlite::Result<()> {
    if connection.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))? == SCHEMA_VERSION {
        return Ok(());
    }
    let transaction = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let version: i64 = transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version == 0 {
        transaction.execute_batch(
            "CREATE TABLE preferences (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                auto_detect INTEGER NOT NULL CHECK (auto_detect IN (0, 1))
            );
            INSERT INTO preferences VALUES (1, 1);
            CREATE TABLE launch_events (
                id INTEGER PRIMARY KEY,
                timestamp INTEGER NOT NULL DEFAULT (unixepoch()),
                app_id INTEGER NOT NULL,
                handed_off INTEGER NOT NULL CHECK (handed_off IN (0, 1))
            );
            PRAGMA user_version = 1;",
        )?;
    } else if !(1..=SCHEMA_VERSION).contains(&version) {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ERROR),
            Some(format!("Unsupported NYX database schema version {version}")),
        ));
    }
    if version < 2 {
        transaction.execute_batch(
            "CREATE TABLE steam_favourites (app_id INTEGER PRIMARY KEY);
             PRAGMA user_version = 2;",
        )?;
    }
    if version < 3 {
        transaction.execute_batch(
            "CREATE TABLE steam_covers (app_id INTEGER PRIMARY KEY, jpeg BLOB NOT NULL);
             CREATE TABLE collections (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL);
             CREATE TABLE collection_games (
                collection_id INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
                app_id INTEGER NOT NULL,
                PRIMARY KEY (collection_id, app_id)
             );
             PRAGMA user_version = 3;",
        )?;
    }
    if version < 4 {
        transaction.execute_batch(
            "CREATE TABLE library_shelves (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                collection_id INTEGER NOT NULL UNIQUE REFERENCES collections(id) ON DELETE CASCADE
             );
             CREATE TABLE external_games (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_key TEXT NOT NULL UNIQUE,
                name TEXT,
                executable TEXT
             );
             PRAGMA user_version = 4;",
        )?;
    }
    if version < 5 {
        transaction.execute_batch(
            "ALTER TABLE library_shelves ADD COLUMN position INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE library_shelves ADD COLUMN sort_mode TEXT NOT NULL DEFAULT 'az'
                CHECK (sort_mode IN ('az', 'za', 'recently_added'));
             UPDATE library_shelves SET position = id;
             PRAGMA user_version = 5;",
        )?;
    }
    if version < 6 {
        transaction.execute_batch(
            "CREATE TABLE all_games_shelf (
                id INTEGER PRIMARY KEY CHECK (id = 0),
                position INTEGER NOT NULL,
                sort_mode TEXT NOT NULL DEFAULT 'az' CHECK (sort_mode IN ('az', 'za'))
             );
             INSERT INTO all_games_shelf (id, position)
                SELECT 0, COALESCE(MAX(position), 0) + 1 FROM library_shelves;
             PRAGMA user_version = 6;",
        )?;
    }
    if version < 7 {
        transaction.execute_batch(
            "CREATE TABLE library_section_order (section_id INTEGER PRIMARY KEY CHECK (section_id >= -1), position INTEGER NOT NULL);
             PRAGMA user_version = 7;",
        )?;
    }
    if version < 8 {
        transaction.execute_batch(
            "CREATE TABLE game_profiles (
                app_id INTEGER PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                genre TEXT NOT NULL DEFAULT '',
                hidden INTEGER NOT NULL DEFAULT 0,
                launch_args TEXT NOT NULL DEFAULT '[]'
             );
             CREATE TABLE library_preferences (id INTEGER PRIMARY KEY CHECK (id = 1), settings TEXT NOT NULL);
             CREATE TABLE game_sessions (
                id INTEGER PRIMARY KEY,
                app_id INTEGER NOT NULL,
                started_at INTEGER NOT NULL,
                last_seen_at INTEGER NOT NULL CHECK (last_seen_at >= started_at)
             );
             CREATE INDEX game_sessions_by_game ON game_sessions(app_id, started_at DESC);
             CREATE TABLE game_artwork_overrides (
                app_id INTEGER NOT NULL,
                kind TEXT NOT NULL CHECK (kind IN ('hero', 'landscape', 'logo', 'icon', 'hover')),
                bytes BLOB NOT NULL,
                PRIMARY KEY(app_id, kind)
             );
             ALTER TABLE collections ADD COLUMN color TEXT NOT NULL DEFAULT 'violet';
             ALTER TABLE collections ADD COLUMN icon TEXT NOT NULL DEFAULT 'folder';
             PRAGMA user_version = 8;",
        )?;
    }
    if version < 9 {
        transaction.execute_batch(
            "CREATE TABLE recent_games_shelf (
                id INTEGER PRIMARY KEY CHECK (id = -2),
                position INTEGER NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1))
             );
             INSERT INTO recent_games_shelf (id, position) VALUES (-2, -1);
             PRAGMA user_version = 9;",
        )?;
    }
    if version < 10 {
        transaction.execute_batch(
            "ALTER TABLE library_shelves RENAME TO old_library_shelves;
             CREATE TABLE library_shelves (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                collection_id INTEGER NOT NULL UNIQUE REFERENCES collections(id) ON DELETE CASCADE,
                position INTEGER NOT NULL DEFAULT 0,
                sort_mode TEXT NOT NULL DEFAULT 'az' CHECK (sort_mode IN ('az', 'za', 'recently_added', 'playtime'))
             );
             INSERT INTO library_shelves SELECT id, collection_id, position, sort_mode FROM old_library_shelves;
             DROP TABLE old_library_shelves;
             ALTER TABLE all_games_shelf RENAME TO old_all_games_shelf;
             CREATE TABLE all_games_shelf (
                id INTEGER PRIMARY KEY CHECK (id = 0),
                position INTEGER NOT NULL,
                sort_mode TEXT NOT NULL DEFAULT 'az' CHECK (sort_mode IN ('az', 'za', 'playtime'))
             );
             INSERT INTO all_games_shelf SELECT id, position, sort_mode FROM old_all_games_shelf;
             DROP TABLE old_all_games_shelf;
             PRAGMA user_version = 10;",
        )?;
    }
    if version < 11 {
        transaction.execute_batch(
            "CREATE TABLE steam_owned_cache (id INTEGER PRIMARY KEY CHECK (id = 1), account TEXT NOT NULL, games TEXT NOT NULL);
             PRAGMA user_version = 11;",
        )?;
    }
    if version < 12 {
        transaction.execute_batch(
            "CREATE TABLE game_activity (
                session_id INTEGER PRIMARY KEY REFERENCES game_sessions(id) ON DELETE CASCADE
             );
             INSERT INTO game_activity SELECT id FROM game_sessions;
             CREATE TRIGGER record_game_activity AFTER INSERT ON game_sessions
             BEGIN INSERT INTO game_activity VALUES (NEW.id); END;
             PRAGMA user_version = 12;",
        )?;
    }
    if version < 13 {
        transaction.execute_batch(
            "CREATE TABLE daily_playtime (
                app_id INTEGER NOT NULL,
                day TEXT NOT NULL,
                spans TEXT NOT NULL,
                seconds INTEGER NOT NULL,
                sessions INTEGER NOT NULL,
                longest INTEGER NOT NULL,
                first_seen INTEGER NOT NULL,
                last_seen INTEGER NOT NULL,
                PRIMARY KEY (app_id, day)
             );
             CREATE INDEX daily_playtime_by_end ON daily_playtime(last_seen);
             CREATE VIEW playtime_spans AS
                SELECT app_id, started_at, last_seen_at FROM game_sessions
                UNION ALL
                SELECT app_id, json_extract(value, '$[0]'), json_extract(value, '$[1]')
                FROM daily_playtime, json_each(spans);
             PRAGMA user_version = 13;",
        )?;
        compact_all_sessions(&transaction)?;
    }
    if version < 14 {
        transaction.execute_batch(
            "CREATE TABLE steam_achievement_opt_in (id INTEGER PRIMARY KEY CHECK (id = 1), account TEXT NOT NULL);
             CREATE TABLE steam_achievement_cache (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, account TEXT NOT NULL, app_id INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL, entries TEXT NOT NULL, UNIQUE(account, app_id)
             );
             PRAGMA user_version = 14;",
        )?;
    }
    if version < 15 {
        transaction.execute_batch("ALTER TABLE preferences ADD COLUMN start_in_tray INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE preferences ADD COLUMN close_to_tray INTEGER NOT NULL DEFAULT 1;
            PRAGMA user_version = 15;")?;
    }
    if version < 16 {
        transaction.execute_batch("CREATE TABLE overlay_preferences (id INTEGER PRIMARY KEY CHECK (id = 1), settings TEXT NOT NULL);
            PRAGMA user_version = 16;")?;
    }
    if version < 17 {
        transaction.execute_batch("ALTER TABLE game_profiles ADD COLUMN exclude_from_total INTEGER NOT NULL DEFAULT 0 CHECK (exclude_from_total IN (0, 1));
            PRAGMA user_version = 17;")?;
    }
    if version < 18 {
        transaction.execute_batch("ALTER TABLE library_section_order RENAME TO previous_library_section_order;
            CREATE TABLE library_section_order (section_id INTEGER PRIMARY KEY CHECK (section_id >= -2), position INTEGER NOT NULL);
            INSERT INTO library_section_order SELECT section_id, position FROM previous_library_section_order;
            DROP TABLE previous_library_section_order;
            PRAGMA user_version = 18;")?;
    }
    transaction.commit()
}

#[derive(Default, Deserialize, Serialize)]
pub(crate) struct GameProfile {
    pub title: String,
    pub genre: String,
    pub hidden: bool,
    pub launch_args: Vec<String>,
    #[serde(default)]
    pub exclude_from_total: bool,
}

fn decode_json<T: serde::de::DeserializeOwned>(raw: &str) -> rusqlite::Result<T> {
    serde_json::from_str(raw).map_err(|error| rusqlite::Error::FromSqlConversionFailure(
        0, rusqlite::types::Type::Text, Box::new(error),
    ))
}

pub(crate) fn profiles(connection: &Connection) -> rusqlite::Result<Vec<(i64, GameProfile)>> {
    let mut query = connection.prepare("SELECT app_id, title, genre, hidden, launch_args, exclude_from_total FROM game_profiles")?;
    let rows = query.query_map([], |row| Ok((row.get(0)?, GameProfile {
        title: row.get(1)?, genre: row.get(2)?, hidden: row.get(3)?,
        launch_args: decode_json(&row.get::<_, String>(4)?)?,
        exclude_from_total: row.get(5)?,
    })))?;
    rows.collect()
}

pub(crate) fn save_profile(connection: &Connection, id: i64, profile: GameProfile) -> rusqlite::Result<()> {
    let args = serde_json::to_string(&profile.launch_args)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    connection.execute(
        "INSERT OR REPLACE INTO game_profiles (app_id, title, genre, hidden, launch_args, exclude_from_total)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, profile.title, profile.genre, profile.hidden, args, profile.exclude_from_total],
    )?;
    Ok(())
}

pub(crate) fn standalone_args(connection: &Connection, id: i64) -> rusqlite::Result<Vec<String>> {
    let value: Option<String> = connection.query_row("SELECT launch_args FROM game_profiles WHERE app_id = ?1",
        [id], |row| row.get(0)).optional()?;
    value.map(|raw| decode_json(&raw)).unwrap_or(Ok(Vec::new()))
}

pub(crate) fn library_preferences(connection: &Connection) -> rusqlite::Result<Option<String>> {
    connection.query_row("SELECT settings FROM library_preferences WHERE id = 1", [], |row| row.get(0)).optional()
}

pub(crate) fn save_library_preferences(connection: &Connection, json: &str) -> rusqlite::Result<()> {
    connection.execute("INSERT OR REPLACE INTO library_preferences VALUES (1, ?1)", [json])?;
    Ok(())
}

pub(crate) fn additional_artwork(connection: &Connection, id: i64, kind: &str) -> rusqlite::Result<Option<Vec<u8>>> {
    connection.query_row("SELECT bytes FROM game_artwork_overrides WHERE app_id = ?1 AND kind = ?2",
        params![id, kind], |row| row.get(0)).optional()
}

pub(crate) fn custom_banner(connection: &Connection, id: i64) -> rusqlite::Result<Option<Vec<u8>>> {
    if let Some(bytes) = additional_artwork(connection, id, "hero")? {
        return Ok(Some(bytes));
    }
    additional_artwork(connection, id, "landscape")
}

pub(crate) fn clear_custom_banner(connection: &Connection, id: i64) -> rusqlite::Result<()> {
    connection.execute("DELETE FROM game_artwork_overrides WHERE app_id = ?1 AND kind IN ('hero', 'landscape')", [id])?;
    Ok(())
}

pub(crate) fn save_additional_artwork(connection: &Connection, id: i64, kind: &str, bytes: Option<Vec<u8>>) -> rusqlite::Result<()> {
    if let Some(bytes) = bytes {
        connection.execute("INSERT OR REPLACE INTO game_artwork_overrides VALUES (?1, ?2, ?3)", params![id, kind, bytes])?;
    } else {
        connection.execute("DELETE FROM game_artwork_overrides WHERE app_id = ?1 AND kind = ?2", params![id, kind])?;
    }
    Ok(())
}

pub(crate) fn artwork_types(connection: &Connection, id: i64) -> rusqlite::Result<Vec<String>> {
    let mut query = connection.prepare("SELECT kind FROM game_artwork_overrides WHERE app_id = ?1")?;
    let rows = query.query_map([id], |row| row.get(0))?;
    rows.collect()
}

pub(crate) fn import_artwork(connection: &mut Connection, id: i64, images: Vec<(String, Vec<u8>)>) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    for (kind, bytes) in images {
        if kind == "cover" {
            set_custom_cover(&transaction, id, Some(bytes))?;
        } else {
            save_additional_artwork(&transaction, id, &kind, Some(bytes))?;
        }
    }
    transaction.commit()
}

pub(crate) fn reset_artwork(connection: &mut Connection, id: i64) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    set_custom_cover(&transaction, id, None)?;
    transaction.execute("DELETE FROM game_artwork_overrides WHERE app_id = ?1", [id])?;
    transaction.commit()
}

#[derive(Serialize)]
pub(crate) struct GameSummary {
    app_id: i64,
    last_seen: i64,
    seconds: i64,
    sessions: i64,
    unique_days: i64,
    first_seen: i64,
    longest: i64,
}

pub(crate) fn game_summaries(connection: &Connection) -> rusqlite::Result<Vec<GameSummary>> {
    let mut query = connection.prepare(
        "WITH RECURSIVE play_days(app_id, day, last_day) AS (
            SELECT app_id, date(started_at, 'unixepoch', 'localtime'),
                   date(MAX(started_at, last_seen_at - 1), 'unixepoch', 'localtime')
            FROM game_sessions
            UNION
            SELECT app_id, date(day, '+1 day'), last_day FROM play_days WHERE day < last_day
         ), all_days AS (
            SELECT app_id, day FROM play_days UNION SELECT app_id, day FROM daily_playtime
         ), day_counts AS (
            SELECT app_id, COUNT(*) AS unique_days FROM all_days GROUP BY app_id
         ), totals AS (
            SELECT app_id, started_at AS first_seen, last_seen_at AS last_seen,
                   last_seen_at - started_at AS seconds, 1 AS sessions, last_seen_at - started_at AS longest FROM game_sessions
            UNION ALL
            SELECT app_id, first_seen, last_seen, seconds, sessions, longest FROM daily_playtime
         )
         SELECT totals.app_id, MAX(last_seen), SUM(seconds), SUM(sessions), unique_days, MIN(first_seen), MAX(longest)
         FROM totals JOIN day_counts USING (app_id) GROUP BY totals.app_id",
    )?;
    let rows = query.query_map([], |row| Ok(GameSummary {
        app_id: row.get(0)?, last_seen: row.get(1)?, seconds: row.get(2)?, sessions: row.get(3)?, unique_days: row.get(4)?,
        first_seen: row.get(5)?, longest: row.get(6)?,
    }))?;
    rows.collect()
}

impl GameSummary {
    pub(crate) fn last_seen(&self) -> i64 { self.last_seen }
}

fn visit_playtime(connection: &Connection, since: i64, until: i64, mut visit: impl FnMut(i64, i64)) -> rusqlite::Result<()> {
    let mut query = connection.prepare(
        "SELECT started_at, last_seen_at FROM playtime_spans
         WHERE last_seen_at > ?1 AND started_at < ?2
           AND NOT EXISTS (SELECT 1 FROM game_profiles p
                           WHERE p.app_id = playtime_spans.app_id AND p.exclude_from_total = 1)
         ORDER BY started_at",
    )?;
    let mut rows = query.query(params![since, until])?;
    let mut covered_until = since;
    while let Some(row) = rows.next()? {
        let start = row.get::<_, i64>(0)?.max(covered_until);
        let end = row.get::<_, i64>(1)?.min(until);
        if end > start {
            visit(start, end);
            covered_until = end;
        }
    }
    Ok(())
}

pub(crate) fn total_seconds_since(connection: &Connection, since: i64) -> rusqlite::Result<i64> {
    let mut seconds = 0;
    visit_playtime(connection, since, i64::MAX, |start, end| seconds += end - start)?;
    Ok(seconds)
}

#[derive(Serialize)]
pub(crate) struct PlayDay {
    date: String,
    seconds: i64,
}

pub(crate) fn recent_play_days(connection: &Connection, now: i64) -> rusqlite::Result<Vec<PlayDay>> {
    let mut query = connection.prepare(
        "WITH RECURSIVE recent(day, remaining) AS (
            SELECT date(?1, 'unixepoch', 'localtime', '-6 days'), 6
            UNION ALL SELECT date(day, '+1 day'), remaining - 1 FROM recent WHERE remaining > 0
         )
         SELECT day, unixepoch(day, 'utc'), unixepoch(date(day, '+1 day'), 'utc')
         FROM recent ORDER BY day",
    )?;
    let mut days = query.query_map([now], |row| Ok((
        PlayDay { date: row.get(0)?, seconds: 0 }, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?,
    )))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let since = days[0].1;
    visit_playtime(connection, since, now, |start, end| {
        for (day, from, to) in &mut days {
            day.seconds += (end.min(*to) - start.max(*from)).max(0);
        }
    })?;
    Ok(days.into_iter().map(|(day, _, _)| day).collect())
}

pub(crate) fn game_seconds_since(connection: &Connection, id: i64, since: i64) -> rusqlite::Result<i64> {
    connection.query_row(
        "SELECT COALESCE(SUM(last_seen_at - MAX(started_at, ?2)), 0)
         FROM playtime_spans WHERE app_id = ?1 AND last_seen_at > ?2",
        params![id, since], |row| row.get(0),
    )
}

#[derive(Deserialize, Serialize)]
pub(crate) struct SessionRow {
    pub id: i64,
    pub started: i64,
    pub ended: i64,
}

pub(crate) fn game_history(connection: &Connection, id: i64) -> rusqlite::Result<Vec<SessionRow>> {
    let mut query = connection.prepare(
        "SELECT id, started_at, last_seen_at FROM game_sessions
         JOIN game_activity ON session_id = id
         WHERE app_id = ?1 ORDER BY started_at DESC, id DESC LIMIT 30",
    )?;
    let rows = query.query_map([id], |row| Ok(SessionRow { id: row.get(0)?, started: row.get(1)?, ended: row.get(2)? }))?;
    rows.collect()
}

pub(crate) fn recent_playtime_sessions(connection: &Connection, id: i64) -> rusqlite::Result<Vec<SessionRow>> {
    let mut query = connection.prepare(
        "SELECT row_number() OVER (ORDER BY started_at DESC), started_at, last_seen_at
         FROM playtime_spans WHERE app_id = ?1 AND last_seen_at >= unixepoch() - 31 * 86400
         ORDER BY started_at DESC",
    )?;
    let rows = query.query_map([id], |row| Ok(SessionRow { id: row.get(0)?, started: row.get(1)?, ended: row.get(2)? }))?;
    rows.collect()
}

pub(crate) fn remove_session(connection: &Connection, app_id: i64, session: SessionRow) -> rusqlite::Result<bool> {
    connection.execute(
        "DELETE FROM game_activity WHERE session_id IN (
            SELECT id FROM game_sessions WHERE id = ?1 AND app_id = ?2 AND started_at = ?3 AND last_seen_at = ?4
         )",
        params![session.id, app_id, session.started, session.ended],
    ).map(|count| count == 1)
}

#[derive(Serialize, Deserialize)]
pub(crate) struct PlaytimeBackup {
    pub version: u32,
    pub sessions: Vec<BackupSession>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    days: Vec<BackupDay>,
}

#[derive(Serialize, Deserialize)]
struct BackupDay {
    game: BackupGame,
    #[serde(flatten)]
    totals: DayTotals,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct BackupSession {
    game: BackupGame,
    started: i64,
    ended: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    activity_deleted: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum BackupGame { Steam(u32), External(String) }

pub(crate) fn export_playtime(connection: &Connection) -> rusqlite::Result<PlaytimeBackup> {
    let mut query = connection.prepare(
        "SELECT s.app_id, e.source_key, s.started_at, s.last_seen_at, a.session_id IS NULL FROM game_sessions s
         LEFT JOIN external_games e ON e.id + ?1 = s.app_id
         LEFT JOIN game_activity a ON a.session_id = s.id ORDER BY s.started_at, s.id",
    )?;
    let sessions = query.query_map([EXTERNAL_OFFSET], |row| {
        let id: i64 = row.get(0)?;
        let external: Option<String> = row.get(1)?;
        let game = match external {
            Some(key) => BackupGame::External(key),
            None => BackupGame::Steam(u32::try_from(id).map_err(|_| rusqlite::Error::InvalidQuery)?),
        };
        Ok(BackupSession { game, started: row.get(2)?, ended: row.get(3)?, activity_deleted: row.get(4)? })
    })?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut query = connection.prepare(
        "SELECT d.app_id, e.source_key, d.day, d.spans, d.sessions, d.longest FROM daily_playtime d
         LEFT JOIN external_games e ON e.id + ?1 = d.app_id ORDER BY d.day, d.app_id",
    )?;
    let days = query.query_map([EXTERNAL_OFFSET], |row| {
        let id: i64 = row.get(0)?;
        let game = match row.get::<_, Option<String>>(1)? {
            Some(key) => BackupGame::External(key),
            None => BackupGame::Steam(u32::try_from(id).map_err(|_| rusqlite::Error::InvalidQuery)?),
        };
        let spans: String = row.get(3)?;
        Ok(BackupDay { game, totals: DayTotals {
            day: row.get(2)?, spans: serde_json::from_str(&spans).map_err(|_| rusqlite::Error::InvalidQuery)?,
            sessions: row.get(4)?, longest: row.get(5)?,
        } })
    })?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(PlaytimeBackup { version: 2, sessions, days })
}

impl PlaytimeBackup {
    pub(crate) fn len(&self) -> usize { self.sessions.len() + self.days.len() }

    pub(crate) fn validate(&self, latest: i64) -> bool {
        let valid_game = |game: &BackupGame| match game {
                BackupGame::Steam(id) => *id > 0,
                BackupGame::External(key) => key.len() <= 2048 && !key.chars().any(char::is_control)
                    && key.split_once(':').is_some_and(|(source, id)| !id.is_empty() &&
                        matches!(source, "epic" | "riot" | "xbox" | "ea" | "ubisoft" | "rockstar" | "battlenet" | "lunar" | "standalone")),
        };
        matches!(self.version, 1 | 2) && self.len() <= 200_000 && self.sessions.iter().all(|session| {
            valid_game(&session.game) && session.started > 0 && session.ended >= session.started && session.ended <= latest
        }) && self.days.iter().all(|entry| {
            let totals = &entry.totals;
            let day = totals.day.as_bytes();
            valid_game(&entry.game) && day.len() == 10
                && day.iter().enumerate().all(|(index, byte)| if matches!(index, 4 | 7) { *byte == b'-' } else { byte.is_ascii_digit() })
                && (0..=i64::from(u32::MAX)).contains(&totals.sessions) && (0..=latest).contains(&totals.longest)
                && !totals.spans.is_empty() && totals.spans.iter().all(|[start, end]| *start > 0 && end >= start && *end <= latest)
        })
    }
}

pub(crate) fn import_playtime(connection: &mut Connection, backup: PlaytimeBackup) -> rusqlite::Result<usize> {
    let transaction = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut changed = 0;
    for entry in backup.days {
        let app_id = match entry.game {
            BackupGame::Steam(id) => i64::from(id),
            BackupGame::External(key) => register_external(&transaction, &key, None, None)?,
        };
        changed += usize::from(merge_day(&transaction, app_id, entry.totals, true)?);
    }
    for session in backup.sessions {
        let id = match session.game {
            BackupGame::Steam(id) => i64::from(id),
            BackupGame::External(key) => register_external(&transaction, &key, None, None)?,
        };
        // A playtime export created mid-session may contain a shorter copy of a session already recorded here.
        let existing: Option<(i64, i64)> = transaction.query_row(
            "SELECT id, last_seen_at FROM game_sessions WHERE app_id = ?1 AND started_at = ?2
             ORDER BY last_seen_at DESC LIMIT 1", params![id, session.started], |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional()?;
        match existing {
            Some((row, end)) if session.ended > end => {
                changed += transaction.execute("UPDATE game_sessions SET last_seen_at = ?1 WHERE id = ?2", params![session.ended, row])?;
            }
            Some(_) => {}
            None => changed += usize::from(fold_session(&transaction, id, session.started, session.ended, true)?),
        }
    }
    transaction.commit()?;
    Ok(changed)
}

pub(crate) fn start_session(connection: &Connection, game_id: i64, time: i64) -> rusqlite::Result<i64> {
    connection.execute("INSERT INTO game_sessions (app_id, started_at, last_seen_at) VALUES (?1, ?2, ?2)",
        params![game_id, time])?;
    Ok(connection.last_insert_rowid())
}

// Live queries use connection-local views so existing statistics apply the same
// overlap, date and launcher rules to both saved and unsaved playtime.
pub(crate) fn include_live_playtime(
    connection: &Connection,
    sessions: impl IntoIterator<Item = (i64, Option<i64>, i64, i64)>,
) -> rusqlite::Result<()> {
    let mut sessions = sessions.into_iter().peekable();
    if sessions.peek().is_none() { return Ok(()); }
    connection.execute_batch(
        "PRAGMA temp_store = MEMORY;
         CREATE TEMP TABLE live_sessions (app_id, saved_id, started_at, last_seen_at);
         CREATE TEMP VIEW game_sessions AS
            SELECT s.id, s.app_id, s.started_at, MAX(s.last_seen_at, COALESCE(l.last_seen_at, s.last_seen_at)) AS last_seen_at
            FROM main.game_sessions s LEFT JOIN live_sessions l
              ON l.saved_id = s.id AND l.app_id = s.app_id AND l.started_at = s.started_at
            UNION ALL
            SELECT -rowid, app_id, started_at, last_seen_at FROM live_sessions WHERE saved_id IS NULL;
         CREATE TEMP VIEW playtime_spans AS
            SELECT app_id, started_at, last_seen_at FROM temp.game_sessions
            UNION ALL
            SELECT app_id, json_extract(value, '$[0]'), json_extract(value, '$[1]')
            FROM main.daily_playtime, json_each(spans);",
    )?;
    let mut insert = connection.prepare("INSERT INTO live_sessions VALUES (?1, ?2, ?3, ?4)")?;
    for session in sessions { insert.execute(session)?; }
    Ok(())
}

pub(crate) fn save_tracked_session(
    connection: &mut Connection, game: i64, id: Option<i64>, started: i64, ended: i64, finished: bool,
) -> rusqlite::Result<Option<i64>> {
    let transaction = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let id = match id {
        Some(id) => id,
        None => start_session(&transaction, game, started)?,
    };
    let saved = update_session(&transaction, id, game, started, ended)?;
    if saved && finished { finish_saved_session(&transaction, id, game, started)?; }
    transaction.commit()?;
    Ok(saved.then_some(id))
}

pub(crate) fn update_session(connection: &Connection, id: i64, game_id: i64, started: i64, time: i64) -> rusqlite::Result<bool> {
    let updated = connection.execute(
        "UPDATE game_sessions SET last_seen_at = MAX(last_seen_at, ?1) WHERE id = ?2 AND app_id = ?3 AND started_at = ?4",
        params![time, id, game_id, started],
    )?;
    Ok(updated != 0)
}

#[derive(Clone, Serialize, Deserialize)]
struct DayTotals {
    day: String,
    spans: Vec<[i64; 2]>,
    sessions: i64,
    longest: i64,
}

fn read_day(connection: &Connection, app_id: i64, day: &str) -> rusqlite::Result<Option<DayTotals>> {
    let row: Option<(String, i64, i64)> = connection.query_row(
        "SELECT spans, sessions, longest FROM daily_playtime WHERE app_id = ?1 AND day = ?2",
        params![app_id, day], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional()?;
    row.map(|(spans, sessions, longest)| Ok(DayTotals {
        day: day.to_owned(), spans: serde_json::from_str(&spans).map_err(|_| rusqlite::Error::InvalidQuery)?,
        sessions, longest,
    })).transpose()
}

fn merge_day(connection: &Connection, app_id: i64, mut incoming: DayTotals, importing: bool) -> rusqlite::Result<bool> {
    let previous = read_day(connection, app_id, &incoming.day)?;
    if let Some(old) = &previous {
        // Imported snapshots can overlap earlier imports. Retain coverage once and prefer
        // the larger session count when the two snapshots cover some of the same time.
        let overlaps = importing && incoming.spans.iter().any(|[start, end]| old.spans.iter()
            .any(|[a, b]| (*start < *b && *a < *end) || (start == a && end == b)));
        incoming.sessions = if overlaps { incoming.sessions.max(old.sessions) }
            else { incoming.sessions + old.sessions };
        incoming.longest = incoming.longest.max(old.longest);
        incoming.spans.extend_from_slice(&old.spans);
    }
    incoming.spans.sort_unstable();
    let mut merged: Vec<[i64; 2]> = Vec::with_capacity(incoming.spans.len());
    for [start, end] in incoming.spans {
        if let Some(last) = merged.last_mut().filter(|last| start <= last[1]) {
            last[1] = last[1].max(end);
        } else {
            merged.push([start, end]);
        }
    }
    if previous.is_some_and(|old| old.spans == merged && old.sessions == incoming.sessions && old.longest == incoming.longest) {
        return Ok(false);
    }
    let start = merged.first().ok_or(rusqlite::Error::InvalidQuery)?[0];
    let end = merged.last().ok_or(rusqlite::Error::InvalidQuery)?[1];
    let seconds: i64 = merged.iter().map(|[start, end]| end - start).sum();
    let spans = serde_json::to_string(&merged).map_err(|_| rusqlite::Error::InvalidQuery)?;
    connection.execute(
        "INSERT INTO daily_playtime VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(app_id, day) DO UPDATE SET spans = excluded.spans, seconds = excluded.seconds,
         sessions = excluded.sessions, longest = excluded.longest, first_seen = excluded.first_seen, last_seen = excluded.last_seen",
        params![app_id, incoming.day, spans, seconds, incoming.sessions, incoming.longest, start, end],
    )?;
    Ok(true)
}

fn fold_session(connection: &Connection, app_id: i64, started: i64, ended: i64, importing: bool) -> rusqlite::Result<bool> {
    let mut cursor = started;
    let mut changed = false;
    loop {
        let (day, next_day): (String, i64) = connection.query_row(
            "SELECT date(?1, 'unixepoch', 'localtime'),
                    unixepoch(date(?1, 'unixepoch', 'localtime', '+1 day'), 'utc')",
            [cursor], |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if next_day <= cursor { return Err(rusqlite::Error::InvalidQuery); }
        changed |= merge_day(connection, app_id, DayTotals {
            day, spans: vec![[cursor, ended.min(next_day)]],
            sessions: i64::from(cursor == started),
            longest: if cursor == started { ended - started } else { 0 },
        }, importing)?;
        if ended <= next_day { break; }
        cursor = next_day;
    }
    Ok(changed)
}

fn compact_all_sessions(connection: &Connection) -> rusqlite::Result<()> {
    let mut query = connection.prepare("SELECT app_id, started_at, last_seen_at FROM game_sessions ORDER BY id")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        fold_session(connection, row.get(0)?, row.get(1)?, row.get(2)?, false)?;
    }
    connection.execute_batch("DELETE FROM game_activity; DELETE FROM game_sessions;")
}

pub(crate) fn recover_sessions(connection: &mut Connection) -> rusqlite::Result<()> {
    let transaction = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    compact_all_sessions(&transaction)?;
    transaction.commit()
}

#[cfg(test)]
pub(crate) fn finish_session(connection: &mut Connection, id: i64, app_id: i64, started: i64) -> rusqlite::Result<()> {
    let transaction = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    finish_saved_session(&transaction, id, app_id, started)?;
    transaction.commit()
}

fn finish_saved_session(connection: &Connection, id: i64, app_id: i64, started: i64) -> rusqlite::Result<()> {
    let ended = connection.query_row(
        "SELECT last_seen_at FROM game_sessions WHERE id = ?1 AND app_id = ?2 AND started_at = ?3",
        params![id, app_id, started], |row| row.get(0),
    ).optional()?;
    if let Some(ended) = ended {
        fold_session(connection, app_id, started, ended, false)?;
        connection.execute("DELETE FROM game_activity WHERE session_id = ?1", [id])?;
        connection.execute("DELETE FROM game_sessions WHERE id = ?1", [id])?;
    }
    Ok(())
}

pub(crate) fn set_memberships(connection: &mut Connection, collection: i64, games: &[i64], enabled: bool) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    {
        let sql = if enabled { "INSERT OR IGNORE INTO collection_games VALUES (?1, ?2)" }
            else { "DELETE FROM collection_games WHERE collection_id = ?1 AND app_id = ?2" };
        let mut statement = transaction.prepare(sql)?;
        for game in games {
            statement.execute(params![collection, game])?;
        }
    }
    transaction.commit()
}

pub(crate) fn sidebar_order(connection: &Connection) -> rusqlite::Result<Vec<i64>> {
    let mut query = connection.prepare("SELECT section_id FROM library_section_order ORDER BY position")?;
    let rows = query.query_map([], |row| row.get(0))?;
    rows.collect()
}

pub(crate) fn save_sidebar_order(connection: &mut Connection, order: &[i64]) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    transaction.execute("DELETE FROM library_section_order", [])?;
    {
        let mut statement = transaction.prepare("INSERT INTO library_section_order VALUES (?1, ?2)")?;
        for (position, id) in order.iter().enumerate() {
            statement.execute(params![id, position])?;
        }
    }
    transaction.commit()
}

#[derive(Serialize)]
pub(crate) struct Collection {
    id: i64,
    name: String,
    games: Vec<i64>,
    color: String,
    icon: String,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum CollectionChange {
    Create { name: String },
    Rename { id: i64, name: String },
    Delete { id: i64 },
    Membership { id: i64, app_id: i64, enabled: bool },
    Shelf { id: i64, enabled: bool },
    RecentShelf { enabled: bool },
    ShelfSort { id: i64, sort: ShelfSort },
    ShelfMove { id: i64, target: i64 },
    Style { id: i64, color: String, icon: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ShelfSort {
    Az,
    Za,
    RecentlyAdded,
    Playtime,
}

#[derive(Serialize)]
pub(crate) struct Shelf {
    collection_id: i64,
    sort_mode: String,
    enabled: bool,
}

pub(crate) fn collections(connection: &Connection) -> rusqlite::Result<Vec<Collection>> {
    let mut query = connection.prepare("SELECT id, name, color, icon FROM collections ORDER BY name COLLATE NOCASE, id")?;
    let mut members = connection.prepare("SELECT app_id FROM collection_games WHERE collection_id = ?1 ORDER BY rowid")?;
    let rows = query.query_map([], |row| Ok(Collection {
        id: row.get(0)?, name: row.get(1)?, games: Vec::new(), color: row.get(2)?, icon: row.get(3)?,
    }))?;
    rows.map(|row| {
        let mut collection = row?;
        collection.games = members.query_map([collection.id], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(collection)
    }).collect()
}

pub(crate) fn change_collection(connection: &mut Connection, change: CollectionChange) -> rusqlite::Result<Vec<Collection>> {
    let transaction = connection.transaction()?;
    match change {
        CollectionChange::Create { name } => {
            transaction.execute("INSERT INTO collections (name) VALUES (?1)", [name.trim()])?;
        }
        CollectionChange::Rename { id, name } => {
            transaction.execute("UPDATE collections SET name = ?1 WHERE id = ?2", params![name.trim(), id])?;
        }
        CollectionChange::Style { id, color, icon } => {
            transaction.execute("UPDATE collections SET color = ?1, icon = ?2 WHERE id = ?3", params![color, icon, id])?;
        }
        CollectionChange::Delete { id } => {
            transaction.execute("DELETE FROM collections WHERE id = ?1", [id])?;
        }
        CollectionChange::Membership { id, app_id, enabled } => {
            let statement = if enabled {
                "INSERT OR IGNORE INTO collection_games VALUES (?1, ?2)"
            } else {
                "DELETE FROM collection_games WHERE collection_id = ?1 AND app_id = ?2"
            };
            transaction.execute(statement, params![id, app_id])?;
        }
        CollectionChange::Shelf { id, enabled } => {
            if enabled {
                let last_category: i64 = transaction.query_row(
                    "SELECT COALESCE(MAX(position), -1) FROM library_shelves", [], |row| row.get(0),
                )?;
                let all_games: i64 = transaction.query_row(
                    "SELECT position FROM all_games_shelf", [], |row| row.get(0),
                )?;
                let recent: i64 = transaction.query_row(
                    "SELECT position FROM recent_games_shelf", [], |row| row.get(0),
                )?;
                let position = if all_games > last_category { all_games } else { last_category.max(recent) + 1 };
                let inserted = transaction.execute(
                    "INSERT OR IGNORE INTO library_shelves (collection_id, position) VALUES (?1, ?2)",
                    params![id, position],
                )?;
                if inserted != 0 && position == all_games {
                    transaction.execute(
                        "UPDATE all_games_shelf SET position = position + 1", [],
                    )?;
                    transaction.execute("UPDATE recent_games_shelf SET position = position + 1 WHERE position >= ?1", [position])?;
                }
            } else {
                transaction.execute("DELETE FROM library_shelves WHERE collection_id = ?1", [id])?;
            }
        }
        CollectionChange::RecentShelf { enabled } => {
            transaction.execute("UPDATE recent_games_shelf SET enabled = ?1", [enabled])?;
        }
        CollectionChange::ShelfSort { id, sort } => {
            let value = match sort {
                ShelfSort::Az => "az",
                ShelfSort::Za => "za",
                ShelfSort::RecentlyAdded => "recently_added",
                ShelfSort::Playtime => "playtime",
            };
            if id == 0 {
                transaction.execute("UPDATE all_games_shelf SET sort_mode = ?1", [value])?;
            } else {
                transaction.execute("UPDATE library_shelves SET sort_mode = ?1 WHERE collection_id = ?2", params![value, id])?;
            }
        }
        CollectionChange::ShelfMove { id, target } => {
            let mut order: Vec<_> = shelves(&transaction)?.into_iter().map(|shelf| shelf.collection_id).collect();
            let from = order.iter().position(|&entry| entry == id);
            let to = order.iter().position(|&entry| entry == target);
            if let (Some(from), Some(to)) = (from, to) {
                order.remove(from);
                order.insert(to, id);
                for (index, collection_id) in order.into_iter().enumerate() {
                    if collection_id == 0 {
                        transaction.execute("UPDATE all_games_shelf SET position = ?1", [index])?;
                    } else if collection_id == -2 {
                        transaction.execute("UPDATE recent_games_shelf SET position = ?1", [index])?;
                    } else {
                        transaction.execute("UPDATE library_shelves SET position = ?1 WHERE collection_id = ?2",
                            params![index, collection_id])?;
                    }
                }
            }
        }
    }
    let updated = collections(&transaction)?;
    transaction.commit()?;
    Ok(updated)
}

pub(crate) fn shelves(connection: &Connection) -> rusqlite::Result<Vec<Shelf>> {
    let mut query = connection.prepare(
        "SELECT collection_id, sort_mode, enabled FROM (
            SELECT collection_id, sort_mode, position, 1 AS enabled FROM library_shelves
            UNION ALL SELECT id, sort_mode, position, 1 FROM all_games_shelf
            UNION ALL SELECT id, 'az', position, enabled FROM recent_games_shelf
         ) ORDER BY position, collection_id",
    )?;
    let rows = query.query_map([], |row| Ok(Shelf { collection_id: row.get(0)?, sort_mode: row.get(1)?, enabled: row.get(2)? }))?;
    rows.collect()
}

pub(crate) const EXTERNAL_OFFSET: i64 = 1_i64 << 32;

pub(crate) fn external_id(connection: &Connection, key: &str) -> rusqlite::Result<i64> {
    connection.query_row("SELECT id + ?1 FROM external_games WHERE source_key = ?2",
        params![EXTERNAL_OFFSET, key], |row| row.get(0))
}

pub(crate) fn register_external(connection: &Connection, key: &str, name: Option<&str>, executable: Option<&str>) -> rusqlite::Result<i64> {
    if let Some(id) = external_id(connection, key).optional()? {
        if let Some(executable) = executable {
            connection.execute("UPDATE external_games SET name = ?1, executable = ?2 WHERE source_key = ?3 AND executable IS NULL", params![name, executable, key])?;
        }
        return Ok(id);
    }
    connection.execute("INSERT OR IGNORE INTO external_games (source_key, name, executable) VALUES (?1, ?2, ?3)",
        params![key, name, executable])?;
    external_id(connection, key)
}

pub(crate) fn external_game(connection: &Connection, game_id: i64) -> rusqlite::Result<(String, Option<String>)> {
    connection.query_row("SELECT source_key, executable FROM external_games WHERE id = ?1",
        [game_id - EXTERNAL_OFFSET], |row| Ok((row.get(0)?, row.get(1)?)))
}

pub(crate) fn standalone_games(connection: &Connection) -> rusqlite::Result<Vec<(i64, String, String)>> {
    let mut query = connection.prepare(
        "SELECT id + ?1, name, executable FROM external_games WHERE executable IS NOT NULL ORDER BY id",
    )?;
    let rows = query.query_map([EXTERNAL_OFFSET], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    rows.collect()
}

pub(crate) fn remove_standalone_game(connection: &Connection, app_id: i64) -> rusqlite::Result<bool> {
    // Keep the game ID so recorded playtime and library customisations survive re-adding it.
    connection.execute(
        "UPDATE external_games SET executable = NULL
         WHERE id + ?1 = ?2 AND source_key GLOB 'standalone:*' AND executable IS NOT NULL",
        params![EXTERNAL_OFFSET, app_id],
    ).map(|changed| changed == 1)
}

pub(crate) fn custom_cover_ids(connection: &Connection) -> rusqlite::Result<Vec<i64>> {
    let mut query = connection.prepare("SELECT app_id FROM steam_covers")?;
    let rows = query.query_map([], |row| row.get(0))?;
    rows.collect()
}

pub(crate) fn custom_cover(connection: &Connection, app_id: i64) -> rusqlite::Result<Option<Vec<u8>>> {
    connection.query_row("SELECT jpeg FROM steam_covers WHERE app_id = ?1", [app_id], |row| row.get(0)).optional()
}

pub(crate) fn set_custom_cover(connection: &Connection, app_id: i64, jpeg: Option<Vec<u8>>) -> rusqlite::Result<()> {
    if let Some(jpeg) = jpeg {
        connection.execute("INSERT OR REPLACE INTO steam_covers VALUES (?1, ?2)", params![app_id, jpeg])?;
    } else {
        connection.execute("DELETE FROM steam_covers WHERE app_id = ?1", [app_id])?;
    }
    Ok(())
}

pub(crate) fn steam_favourites(connection: &Connection) -> rusqlite::Result<Vec<i64>> {
    let mut query = connection.prepare("SELECT app_id FROM steam_favourites")?;
    let rows = query.query_map([], |row| row.get(0))?;
    rows.collect()
}

pub(crate) fn set_steam_favourite(connection: &Connection, app_id: i64, enabled: bool) -> rusqlite::Result<()> {
    let statement = if enabled {
        "INSERT OR IGNORE INTO steam_favourites VALUES (?1)"
    } else {
        "DELETE FROM steam_favourites WHERE app_id = ?1"
    };
    connection.execute(statement, [app_id])?;
    Ok(())
}

pub(crate) fn auto_detect(connection: &Connection) -> rusqlite::Result<bool> {
    connection.query_row("SELECT auto_detect FROM preferences WHERE id = 1", [], |row| row.get(0))
}

pub(crate) fn set_auto_detect(connection: &Connection, enabled: bool) -> rusqlite::Result<()> {
    connection.execute("UPDATE preferences SET auto_detect = ?1 WHERE id = 1", [enabled])?;
    Ok(())
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DataCategory {
    LaunchHistory,
    GameActivity,
    PlayHistory,
    SteamAchievements,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct DataReview {
    rows: usize,
    newest_id: i64,
    newest_start: i64,
}

#[derive(Serialize)]
pub(crate) struct ApplicationData {
    pub database_bytes: u64,
    pub launch_history: DataReview,
    pub game_activity: DataReview,
    pub play_history: DataReview,
    pub steam_achievements: DataReview,
}

fn data_review(connection: &Connection, category: DataCategory) -> rusqlite::Result<DataReview> {
    let sql = match category {
        DataCategory::LaunchHistory => "SELECT COUNT(*), COALESCE(MAX(id), 0), COALESCE(MAX(timestamp), 0) FROM launch_events",
        DataCategory::SteamAchievements => "SELECT COUNT(*), COALESCE(MAX(id), 0), COALESCE(MAX(updated_at), 0) FROM steam_achievement_cache",
        DataCategory::GameActivity => "SELECT COUNT(*), COALESCE(MAX(id), 0), COALESCE(MAX(started_at), 0)
            FROM game_activity JOIN game_sessions ON session_id = id",
        DataCategory::PlayHistory => "SELECT COUNT(*), COALESCE(MAX(id), 0), COALESCE(MAX(updated), 0)
            FROM (SELECT id, last_seen_at AS updated FROM game_sessions
                  UNION ALL SELECT rowid, last_seen FROM daily_playtime)",
    };
    connection.query_row(sql, [], |row| Ok(DataReview {
        rows: row.get(0)?, newest_id: row.get(1)?, newest_start: row.get(2)?,
    }))
}

pub(crate) fn application_data(connection: &Connection) -> rusqlite::Result<ApplicationData> {
    let pages: u64 = connection.pragma_query_value(None, "page_count", |row| row.get(0))?;
    let page_size: u64 = connection.pragma_query_value(None, "page_size", |row| row.get(0))?;
    Ok(ApplicationData {
        database_bytes: pages * page_size,
        launch_history: data_review(connection, DataCategory::LaunchHistory)?,
        game_activity: data_review(connection, DataCategory::GameActivity)?,
        play_history: data_review(connection, DataCategory::PlayHistory)?,
        steam_achievements: data_review(connection, DataCategory::SteamAchievements)?,
    })
}

#[derive(Deserialize)]
pub(crate) struct DataSelection {
    category: DataCategory,
    reviewed: DataReview,
}

impl DataSelection {
    pub(crate) fn is_steam_achievements(&self) -> bool { matches!(self.category, DataCategory::SteamAchievements) }
    pub(crate) fn is_play_history(&self) -> bool { matches!(self.category, DataCategory::PlayHistory) }
}

#[cfg(test)]
#[test]
fn clearing_steam_achievements_preserves_opt_in_and_owned_games() {
    let mut connection = Connection::open_in_memory().unwrap();
    migrate(&mut connection).unwrap();
    connection.execute_batch(
        "INSERT INTO steam_owned_cache VALUES (1, 'account', '[]');
         INSERT INTO steam_achievement_opt_in VALUES (1, 'account');
         INSERT INTO steam_achievement_cache (account, app_id, updated_at, entries) VALUES ('account', 440, 1, '[]');",
    ).unwrap();
    let category = DataCategory::SteamAchievements;
    let reviewed = application_data(&connection).unwrap().steam_achievements;
    assert_eq!(reviewed.rows, 1);
    assert_eq!(clear_selected_data(&mut connection, vec![DataSelection { category, reviewed }]).unwrap(), Some(1));
    assert_eq!(application_data(&connection).unwrap().steam_achievements.rows, 0);
    for query in ["SELECT COUNT(*) FROM steam_owned_cache", "SELECT COUNT(*) FROM steam_achievement_opt_in"] {
        assert_eq!(connection.query_row(query, [], |row| row.get::<_, i64>(0)).unwrap(), 1);
    }
}

pub(crate) fn clear_selected_data(connection: &mut Connection, items: Vec<DataSelection>) -> rusqlite::Result<Option<usize>> {
    let transaction = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    for item in &items {
        if data_review(&transaction, item.category)? != item.reviewed { return Ok(None); }
    }
    let mut removed = 0;
    for item in items {
        let sql = match item.category {
            DataCategory::LaunchHistory => "DELETE FROM launch_events",
            DataCategory::SteamAchievements => "DELETE FROM steam_achievement_cache",
            DataCategory::GameActivity => "DELETE FROM game_activity",
            DataCategory::PlayHistory => {
                removed += transaction.execute("DELETE FROM daily_playtime", [])?;
                transaction.execute("DELETE FROM game_activity", [])?;
                "DELETE FROM game_sessions"
            }
        };
        removed += transaction.execute(sql, [])?;
    }
    transaction.commit()?;
    Ok(Some(removed))
}

pub(crate) fn record_launch(connection: &mut Connection, app_id: i64, handed_off: bool) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    transaction.execute("INSERT INTO launch_events (app_id, handed_off) VALUES (?1, ?2)", params![app_id, handed_off])?;
    transaction.execute(
        "DELETE FROM launch_events WHERE timestamp < unixepoch() - 7776000
         OR id IN (SELECT id FROM launch_events ORDER BY id DESC LIMIT -1 OFFSET 500)",
        [],
    )?;
    transaction.commit()
}

pub(crate) fn recent_events(connection: &Connection) -> rusqlite::Result<Vec<Event>> {
    let mut query = connection.prepare(
        "SELECT timestamp, app_id, handed_off FROM launch_events
         WHERE timestamp >= unixepoch() - 7776000 ORDER BY id DESC LIMIT 100",
    )?;
    let rows = query.query_map([], |row| Ok(Event {
        timestamp: row.get(0)?,
        app_id: row.get(1)?,
        handed_off: row.get(2)?,
    }))?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_a_manual_game_preserves_its_identity_and_playtime() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        let path = "D:/Games/Manual.exe";
        let key = format!("standalone:{path}");
        let manual = register_external(&connection, &key, Some("Manual"), Some(path)).unwrap();
        let discovered = register_external(&connection, "epic:fixture", None, None).unwrap();
        save_tracked_session(&mut connection, manual, None, 100, 160, true).unwrap();
        assert!(!remove_standalone_game(&connection, discovered).unwrap());
        assert!(!remove_standalone_game(&connection, 440).unwrap());
        assert!(remove_standalone_game(&connection, manual).unwrap());
        assert!(standalone_games(&connection).unwrap().is_empty());
        assert_eq!(game_seconds_since(&connection, manual, 0).unwrap(), 60);
        assert_eq!(register_external(&connection, &key, Some("Manual"), Some(path)).unwrap(), manual);
        assert_eq!(standalone_games(&connection).unwrap().len(), 1);
    }

    #[test]
    fn upgrades_version_fourteen_without_losing_steam_data() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        connection.execute_batch(
            "DROP TABLE overlay_preferences;
             ALTER TABLE preferences DROP COLUMN start_in_tray;
             ALTER TABLE preferences DROP COLUMN close_to_tray;
             ALTER TABLE game_profiles DROP COLUMN exclude_from_total;
             PRAGMA user_version = 14;
             INSERT INTO steam_owned_cache VALUES (1, 'account', '[440]');
             INSERT INTO steam_achievement_opt_in VALUES (1, 'account');
             INSERT INTO steam_achievement_cache (account, app_id, updated_at, entries) VALUES ('account', 440, 1, '[]');",
        ).unwrap();
        set_auto_detect(&connection, false).unwrap();
        set_steam_favourite(&connection, 440, true).unwrap();
        migrate(&mut connection).unwrap();
        assert_eq!(connection.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
        let startup: (bool, bool) = connection.query_row("SELECT start_in_tray, close_to_tray FROM preferences WHERE id = 1", [],
            |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
        assert_eq!(startup, (false, true));
        assert!(!auto_detect(&connection).unwrap());
        assert_eq!(steam_favourites(&connection).unwrap(), vec![440]);
        for query in ["SELECT COUNT(*) FROM steam_owned_cache", "SELECT COUNT(*) FROM steam_achievement_opt_in", "SELECT COUNT(*) FROM steam_achievement_cache"] {
            assert_eq!(connection.query_row(query, [], |row| row.get::<_, i64>(0)).unwrap(), 1);
        }
    }

    #[test]
    fn recent_game_time_counts_only_overlap_for_the_selected_game() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        for (game, start, end) in [(7, 10, 20), (7, 30, 60), (7, 70, 90), (8, 70, 100)] {
            let session = start_session(&connection, game, start).unwrap();
            update_session(&connection, session, game, start, end).unwrap();
        }
        assert_eq!(game_seconds_since(&connection, 7, 45).unwrap(), 35);
        assert_eq!(total_seconds_since(&connection, 45).unwrap(), 45);
        assert_eq!(game_seconds_since(&connection, 7, 90).unwrap(), 0);
    }

    #[test]
    fn overview_activity_splits_midnight_and_counts_overlaps_once() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        let midnight: i64 = connection.query_row(
            "SELECT unixepoch('2025-01-08', 'utc')", [], |row| row.get(0),
        ).unwrap();
        for game in [7, 8] {
            let session = start_session(&connection, game, midnight - 600).unwrap();
            update_session(&connection, session, game, midnight - 600, midnight + 900).unwrap();
        }
        let days = recent_play_days(&connection, midnight + 300).unwrap();
        assert_eq!(days.len(), 7);
        assert_eq!((days[5].date.as_str(), days[5].seconds), ("2025-01-07", 600));
        assert_eq!((days[6].date.as_str(), days[6].seconds), ("2025-01-08", 300));
    }

    #[test]
    fn total_playtime_merges_concurrent_sessions_without_counting_gaps() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        for (game, start, end) in [(7, 10, 50), (8, 20, 30), (9, 40, 70), (10, 40, 70), (7, 80, 100)] {
            let session = start_session(&connection, game, start).unwrap();
            update_session(&connection, session, game, start, end).unwrap();
        }
        assert_eq!(total_seconds_since(&connection, 0).unwrap(), 80);
        assert_eq!(total_seconds_since(&connection, 25).unwrap(), 65);
        assert_eq!(total_seconds_since(&connection, 100).unwrap(), 0);
        assert_eq!(game_seconds_since(&connection, 8, 0).unwrap(), 10);
    }

    #[test]
    fn clearing_application_data_revalidates_review_and_preserves_other_data() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        record_launch(&mut connection, 7, true).unwrap();
        let session = start_session(&connection, 7, 100).unwrap();
        set_steam_favourite(&connection, 7, true).unwrap();
        let reviewed = application_data(&connection).unwrap();
        record_launch(&mut connection, 8, false).unwrap();
        let stale_review = vec![
            DataSelection { category: DataCategory::PlayHistory, reviewed: reviewed.play_history },
            DataSelection { category: DataCategory::LaunchHistory, reviewed: reviewed.launch_history },
        ];
        assert_eq!(clear_selected_data(&mut connection, stale_review).unwrap(), None);
        assert_eq!(game_summaries(&connection).unwrap().len(), 1);
        let reviewed = application_data(&connection).unwrap();
        assert_eq!(clear_selected_data(&mut connection, vec![DataSelection { category: DataCategory::LaunchHistory, reviewed: reviewed.launch_history }]).unwrap(), Some(2));
        assert_eq!(game_summaries(&connection).unwrap().len(), 1);
        assert_eq!(clear_selected_data(&mut connection, vec![DataSelection { category: DataCategory::PlayHistory, reviewed: reviewed.play_history }]).unwrap(), Some(1));
        let replacement = start_session(&connection, 7, 120).unwrap();
        assert_eq!(session, replacement);
        assert!(!update_session(&connection, session, 7, 100, 130).unwrap());
        assert!(update_session(&connection, replacement, 7, 120, 130).unwrap());
        assert_eq!(game_history(&connection, 7).unwrap().iter().map(|row| (row.started, row.ended)).collect::<Vec<_>>(), vec![(120, 130)]);
        assert_eq!(steam_favourites(&connection).unwrap(), vec![7]);
    }

    #[test]
    fn migration_preserves_updated_preference() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        assert!(auto_detect(&connection).unwrap());
        set_auto_detect(&connection, false).unwrap();
        migrate(&mut connection).unwrap();
        assert!(!auto_detect(&connection).unwrap());
    }

    #[test]
    fn launch_log_records_result_and_removes_expired_entries() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        connection.execute("INSERT INTO launch_events VALUES (1, 0, 9, 1)", []).unwrap();
        record_launch(&mut connection, 10, false).unwrap();
        let events = recent_events(&connection).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].app_id, 10);
        assert!(!events[0].handed_off);
    }

    #[test]
    fn upgrades_foundation_database_and_toggles_favourites() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        set_auto_detect(&connection, false).unwrap();
        record_launch(&mut connection, 10, true).unwrap();
        connection.execute_batch(
            "DROP TABLE steam_favourites; DROP TABLE collection_games; DROP TABLE library_shelves;
             DROP TABLE steam_owned_cache; DROP TABLE all_games_shelf; DROP TABLE recent_games_shelf; DROP TABLE external_games; DROP TABLE library_section_order;
             DROP VIEW playtime_spans; DROP TABLE daily_playtime; DROP TABLE steam_achievement_opt_in; DROP TABLE steam_achievement_cache; DROP TABLE overlay_preferences;
             DROP TABLE game_profiles; DROP TABLE library_preferences; DROP TABLE game_activity; DROP TABLE game_sessions; DROP TABLE game_artwork_overrides;
             DROP TABLE collections; DROP TABLE steam_covers;
             ALTER TABLE preferences DROP COLUMN start_in_tray; ALTER TABLE preferences DROP COLUMN close_to_tray;
             PRAGMA user_version = 1;",
        ).unwrap();
        migrate(&mut connection).unwrap();
        assert!(!auto_detect(&connection).unwrap());
        assert_eq!(recent_events(&connection).unwrap().len(), 1);
        set_steam_favourite(&connection, 10, true).unwrap();
        set_steam_favourite(&connection, 10, true).unwrap();
        assert_eq!(steam_favourites(&connection).unwrap(), vec![10]);
        set_steam_favourite(&connection, 10, false).unwrap();
        assert!(steam_favourites(&connection).unwrap().is_empty());
    }

    #[test]
    fn deleting_collection_preserves_games_in_other_collections_and_cover() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.pragma_update(None, "foreign_keys", true).unwrap();
        migrate(&mut connection).unwrap();
        let first = change_collection(&mut connection, CollectionChange::Create { name: "First".into() }).unwrap()[0].id;
        let second = change_collection(&mut connection, CollectionChange::Create { name: "Second".into() }).unwrap()[1].id;
        for id in [first, second] {
            change_collection(&mut connection, CollectionChange::Membership { id, app_id: 7, enabled: true }).unwrap();
            change_collection(&mut connection, CollectionChange::Shelf { id, enabled: true }).unwrap();
        }
        set_custom_cover(&connection, 7, Some(vec![1, 2, 3])).unwrap();
        let result = change_collection(&mut connection, CollectionChange::Delete { id: first }).unwrap();
        assert_eq!(result[0].games, vec![7]);
        assert!(shelves(&connection).unwrap().iter().any(|shelf| shelf.collection_id == second));
        assert!(!shelves(&connection).unwrap().iter().any(|shelf| shelf.collection_id == first));
        assert_eq!(custom_cover(&connection, 7).unwrap(), Some(vec![1, 2, 3]));
        set_custom_cover(&connection, 7, None).unwrap();
        assert!(custom_cover(&connection, 7).unwrap().is_none());
    }

    #[test]
    fn preserves_shelf_order_and_sort_settings() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        let first = change_collection(&mut connection, CollectionChange::Create { name: "First".into() }).unwrap()[0].id;
        let second = change_collection(&mut connection, CollectionChange::Create { name: "Second".into() }).unwrap()[1].id;
        for id in [first, second] {
            change_collection(&mut connection, CollectionChange::Shelf { id, enabled: true }).unwrap();
        }
        change_collection(&mut connection, CollectionChange::ShelfSort { id: second, sort: ShelfSort::RecentlyAdded }).unwrap();
        change_collection(&mut connection, CollectionChange::ShelfMove { id: second, target: first }).unwrap();
        let saved: Vec<_> = shelves(&connection).unwrap().into_iter().filter(|shelf| shelf.collection_id != -2).collect();
        assert_eq!((saved[0].collection_id, saved[0].sort_mode.as_str()), (second, "recently_added"));
        assert_eq!(saved[1].collection_id, first);
        change_collection(&mut connection, CollectionChange::ShelfMove { id: 0, target: second }).unwrap();
        change_collection(&mut connection, CollectionChange::ShelfSort { id: 0, sort: ShelfSort::Za }).unwrap();
        let saved: Vec<_> = shelves(&connection).unwrap().into_iter().filter(|shelf| shelf.collection_id != -2).collect();
        assert_eq!((saved[0].collection_id, saved[0].sort_mode.as_str()), (0, "za"));
        for id in [0, first] {
            change_collection(&mut connection, CollectionChange::ShelfSort { id, sort: ShelfSort::Playtime }).unwrap();
        }
        let sorted_ids: Vec<_> = shelves(&connection).unwrap().into_iter()
            .filter(|shelf| shelf.sort_mode == "playtime").map(|shelf| shelf.collection_id).collect();
        assert_eq!(sorted_ids, vec![0, first]);
    }

    #[test]
    fn counts_local_play_days_without_counting_repeat_sessions_twice() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        let local_time = |date: &str| connection.query_row(
            "SELECT CAST(strftime('%s', ?1, 'utc') AS INTEGER)", [date], |row| row.get::<_, i64>(0),
        ).unwrap();
        for (start, end) in [
            ("2025-01-01 10:00:00", "2025-01-01 10:10:00"),
            ("2025-01-01 23:55:00", "2025-01-02 00:05:00"),
            ("2025-01-02 10:00:00", "2025-01-02 10:10:00"),
        ] {
            let session = start_session(&connection, 7, local_time(start)).unwrap();
            update_session(&connection, session, 7, local_time(start), local_time(end)).unwrap();
        }
        let summary = &game_summaries(&connection).unwrap()[0];
        assert_eq!((summary.unique_days, summary.sessions, summary.seconds), (2, 3, 1800));
    }

    #[test]
    fn legacy_landscape_can_be_used_and_cleared_as_a_banner() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        save_additional_artwork(&connection, 7, "landscape", Some(vec![1])).unwrap();
        assert_eq!(custom_banner(&connection, 7).unwrap(), Some(vec![1]));
        save_additional_artwork(&connection, 7, "hero", Some(vec![2])).unwrap();
        assert_eq!(custom_banner(&connection, 7).unwrap(), Some(vec![2]));
        clear_custom_banner(&connection, 7).unwrap();
        assert_eq!(custom_banner(&connection, 7).unwrap(), None);
    }

    #[test]
    fn recent_shelf_can_move_and_toggle_without_losing_position() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        let recent = |connection: &Connection| shelves(connection).unwrap().into_iter()
            .enumerate().find(|(_, shelf)| shelf.collection_id == -2).unwrap();
        assert_eq!(recent(&connection).0, 0);
        change_collection(&mut connection, CollectionChange::ShelfMove { id: -2, target: 0 }).unwrap();
        change_collection(&mut connection, CollectionChange::RecentShelf { enabled: false }).unwrap();
        migrate(&mut connection).unwrap();
        let (position, shelf) = recent(&connection);
        assert_eq!(position, 1);
        assert!(!shelf.enabled);
        change_collection(&mut connection, CollectionChange::RecentShelf { enabled: true }).unwrap();
        let (position, shelf) = recent(&connection);
        assert_eq!(position, 1);
        assert!(shelf.enabled);
    }

    #[test]
    fn sidebar_order_is_saved_atomically() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        save_sidebar_order(&mut connection, &[4, -1, -2, 0]).unwrap();
        assert!(save_sidebar_order(&mut connection, &[4, 4]).is_err());
        assert_eq!(sidebar_order(&connection).unwrap(), vec![4, -1, -2, 0]);
    }

    #[test]
    fn playtime_uses_only_observed_session_times() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        record_launch(&mut connection, 7, true).unwrap();
        assert!(game_summaries(&connection).unwrap().is_empty());
        let session = start_session(&connection, 7, 100).unwrap();
        update_session(&connection, session, 7, 100, 116).unwrap();
        update_session(&connection, session, 7, 100, 106).unwrap();
        assert_eq!(game_summaries(&connection).unwrap()[0].seconds, 16);
        assert_eq!(game_history(&connection, 7).unwrap().iter().map(|row| (row.started, row.ended)).collect::<Vec<_>>(), vec![(100, 116)]);
    }

    #[test]
    fn playtime_backup_remaps_external_ids_and_merges_without_duplicates() {
        let mut source = Connection::open_in_memory().unwrap();
        migrate(&mut source).unwrap();
        let id = register_external(&source, "epic:n:i:app", None, None).unwrap();
        let original = start_session(&source, id, 100).unwrap();
        update_session(&source, original, id, 100, 125).unwrap();
        let mut target = Connection::open_in_memory().unwrap();
        migrate(&mut target).unwrap();
        register_external(&target, "epic:other:item:game", None, None).unwrap();
        let backup = export_playtime(&source).unwrap();
        assert!(backup.validate(150));
        assert_eq!(import_playtime(&mut target, backup).unwrap(), 1);
        assert_eq!(import_playtime(&mut target, export_playtime(&source).unwrap()).unwrap(), 0);
        let imported_id = external_id(&target, "epic:n:i:app").unwrap();
        assert_ne!(id, imported_id);
        assert_eq!(game_summaries(&target).unwrap()[0].seconds, 25);
    }

    #[test]
    fn session_removal_requires_matching_game_and_reviewed_times() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        let id = start_session(&connection, 440, 100).unwrap();
        update_session(&connection, id, 440, 100, 130).unwrap();
        assert!(!remove_session(&connection, 441, game_history(&connection, 440).unwrap().remove(0)).unwrap());
        assert!(!remove_session(&connection, 440, SessionRow { id, started: 100, ended: 120 }).unwrap());
        assert!(remove_session(&connection, 440, game_history(&connection, 440).unwrap().remove(0)).unwrap());
        assert!(game_history(&connection, 440).unwrap().is_empty());
        assert_eq!(game_summaries(&connection).unwrap()[0].seconds, 30);
        assert_eq!(game_seconds_since(&connection, 440, 0).unwrap(), 30);
    }

    #[test]
    fn clearing_game_activity_preserves_playtime_and_future_activity() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        let session = start_session(&connection, 7, 100).unwrap();
        update_session(&connection, session, 7, 100, 116).unwrap();
        let category = DataCategory::GameActivity;
        let reviewed = data_review(&connection, category).unwrap();
        assert_eq!(clear_selected_data(&mut connection, vec![DataSelection { category, reviewed }]).unwrap(), Some(1));
        assert!(game_history(&connection, 7).unwrap().is_empty());
        assert_eq!(game_summaries(&connection).unwrap()[0].seconds, 16);

        let mut restored = Connection::open_in_memory().unwrap();
        migrate(&mut restored).unwrap();
        import_playtime(&mut restored, export_playtime(&connection).unwrap()).unwrap();
        assert!(game_history(&restored, 7).unwrap().is_empty());
        assert_eq!(game_summaries(&restored).unwrap()[0].seconds, 16);

        start_session(&connection, 7, 200).unwrap();
        assert_eq!(game_history(&connection, 7).unwrap()[0].started, 200);
    }

    #[test]
    fn finished_sessions_share_daily_rows_and_keep_other_games_live() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        let start: i64 = connection.query_row("SELECT unixepoch('2026-12-10 12:00:00', 'utc')", [], |row| row.get(0)).unwrap();
        let other = start_session(&connection, 8, start).unwrap();
        for index in 0..500 {
            let opened = start + index * 5;
            let session = start_session(&connection, 7, opened).unwrap();
            update_session(&connection, session, 7, opened, opened + 2).unwrap();
            finish_session(&mut connection, session, 7, opened).unwrap();
        }
        update_session(&connection, other, 8, start, start + 60).unwrap();
        assert!(game_history(&connection, 7).unwrap().is_empty());
        assert_eq!(game_history(&connection, 8).unwrap().len(), 1);
        let rows: i64 = connection.query_row("SELECT COUNT(*) FROM daily_playtime WHERE app_id = 7", [], |row| row.get(0)).unwrap();
        assert_eq!(rows, 1);
        let first = game_summaries(&connection).unwrap().into_iter().find(|summary| summary.app_id == 7).unwrap();
        assert_eq!((first.seconds, first.sessions, first.unique_days, first.longest), (1_000, 500, 1, 2));
        assert_eq!(total_seconds_since(&connection, start).unwrap(), 1_036);

        let mut restored = Connection::open_in_memory().unwrap();
        migrate(&mut restored).unwrap();
        for expected in [2, 0] {
            let backup = export_playtime(&connection).unwrap();
            assert!(backup.validate(start + 3_000));
            assert_eq!(import_playtime(&mut restored, backup).unwrap(), expected);
        }
        assert!(game_history(&restored, 8).unwrap().is_empty());
        assert_eq!(total_seconds_since(&restored, start).unwrap(), 1_036);
    }

    #[test]
    fn recovers_unfinished_sessions_and_splits_playtime_at_midnight() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        let midnight: i64 = connection.query_row("SELECT unixepoch('2026-12-10', 'utc')", [], |row| row.get(0)).unwrap();
        let id = start_session(&connection, 7, midnight - 20).unwrap();
        update_session(&connection, id, 7, midnight - 20, midnight + 10).unwrap();
        recover_sessions(&mut connection).unwrap();
        recover_sessions(&mut connection).unwrap();
        assert!(game_history(&connection, 7).unwrap().is_empty());
        let summary = game_summaries(&connection).unwrap().remove(0);
        assert_eq!((summary.seconds, summary.sessions, summary.unique_days, summary.longest), (30, 1, 2, 30));
        assert_eq!(game_seconds_since(&connection, 7, midnight).unwrap(), 10);
    }

    #[test]
    fn external_keys_keep_same_id_and_do_not_overlap_steam() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection).unwrap();
        let id = register_external(&connection, "epic:namespace:item:artifact", None, None).unwrap();
        assert!(id > i64::from(u32::MAX));
        assert_eq!(register_external(&connection, "epic:namespace:item:artifact", None, None).unwrap(), id);
        set_steam_favourite(&connection, id, true).unwrap();
        assert_eq!(steam_favourites(&connection).unwrap(), vec![id]);
    }
}
