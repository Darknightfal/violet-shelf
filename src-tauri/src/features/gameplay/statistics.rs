use crate::data::EXTERNAL_OFFSET;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Period { Week, Month, All }

#[derive(Serialize)]
struct GameStats {
    app_id: i64,
    launcher: &'static str,
    seconds: i64,
    sessions: i64,
    longest: i64,
}

#[derive(Serialize)]
struct Bucket {
    date: String,
    seconds: i64,
}

#[derive(Serialize)]
pub(crate) struct Statistics {
    seconds: i64,
    calendar_days: usize,
    longest_session: i64,
    days_played: usize,
    games: Vec<GameStats>,
    trend: Vec<Bucket>,
    granularity: &'static str,
    launchers: BTreeMap<&'static str, i64>,
}

fn launcher_name(app_id: i64, source: Option<&str>) -> &'static str {
    if u32::try_from(app_id).is_ok() { return "Steam"; }
    match source.and_then(|key| key.split_once(':')).map(|(name, _)| name) {
        Some("epic") => "Epic Games",
        Some("riot") => "Riot Client",
        Some("xbox") => "Xbox",
        Some("ea") => "EA app",
        Some("ubisoft") => "Ubisoft Connect",
        Some("rockstar") => "Rockstar Games",
        Some("lunar") => "Lunar Client",
        Some("battlenet") => "Battle.net",
        Some("standalone") => "Standalone",
        _ => "Unknown",
    }
}

pub(crate) fn read(connection: &Connection, now: i64, period: Period, launcher: Option<&str>) -> rusqlite::Result<Statistics> {
    let first = match period {
        Period::Week | Period::Month => now,
        Period::All => connection.query_row("SELECT MIN(started_at) FROM playtime_spans", [], |row| row.get::<_, Option<i64>>(0))?
            .unwrap_or(now).min(now),
    };
    let mut query = connection.prepare(
        "WITH RECURSIVE days(day) AS (
             SELECT CASE ?3 WHEN 6 THEN date(?2, 'unixepoch', 'localtime', '-6 days')
                            WHEN 29 THEN date(?2, 'unixepoch', 'localtime', '-29 days')
                            ELSE date(?1, 'unixepoch', 'localtime') END
             UNION ALL SELECT date(day, '+1 day') FROM days WHERE day < date(?2, 'unixepoch', 'localtime')
         )
         SELECT day, unixepoch(day, 'utc'), unixepoch(date(day, '+1 day'), 'utc') FROM days ORDER BY day",
    )?;
    let day_count = match period { Period::Week => 6, Period::Month => 29, Period::All => 0 };
    let mut days = query.query_map(params![first, now, day_count], |row| Ok((
        row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?, 0_i64,
    )))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let start = days.first().map_or(now, |day| day.1);

    let mut games = BTreeMap::<i64, GameStats>::new();
    let mut launchers = BTreeMap::new();
    let mut launcher_coverage = BTreeMap::new();
    let mut spans = connection.prepare(
        "SELECT s.app_id, s.started_at, s.last_seen_at, e.source_key, COALESCE(p.exclude_from_total, 0)
         FROM playtime_spans s
         LEFT JOIN external_games e ON e.id = s.app_id - ?3
         LEFT JOIN game_profiles p ON p.app_id = s.app_id
         WHERE s.last_seen_at > ?1 AND s.started_at < ?2 ORDER BY s.started_at",
    )?;
    let mut rows = spans.query(params![start, now, EXTERNAL_OFFSET])?;
    let mut covered_until = start;
    while let Some(row) = rows.next()? {
        let app_id = row.get(0)?;
        let source = row.get::<_, Option<String>>(3)?;
        let name = launcher_name(app_id, source.as_deref());
        let from = row.get::<_, i64>(1)?.max(start);
        let to = row.get::<_, i64>(2)?.min(now);
        if to <= from { continue; }
        let excluded = row.get::<_, bool>(4)?;
        let launcher_seconds = launchers.entry(name).or_insert(0);
        if !excluded {
            let until = launcher_coverage.entry(name).or_insert(start);
            let fresh = from.max(*until);
            if to > fresh {
                *launcher_seconds += to - fresh;
                *until = to;
            }
        }
        if launcher.is_some_and(|filter| filter != name) { continue; }
        games.entry(app_id).or_insert(GameStats { app_id, launcher: name, seconds: 0, sessions: 0, longest: 0 }).seconds += to - from;

        if excluded { continue; }

        // Inputs are sorted by start time, so a single cursor is enough to union overlaps.
        let fresh = from.max(covered_until);
        if to <= fresh { continue; }
        let first_day = days.partition_point(|day| day.2 <= fresh);
        for day in days[first_day..].iter_mut().take_while(|day| day.1 < to) {
            day.3 += to.min(day.2) - fresh.max(day.1);
        }
        covered_until = to;
    }

    let mut query = connection.prepare(
        "SELECT app_id, SUM(sessions), MAX(longest), COALESCE(p.exclude_from_total, 0) FROM (
             SELECT app_id, sessions, longest, first_seen AS started FROM daily_playtime
             UNION ALL
             SELECT app_id, 1, MAX(0, MIN(last_seen_at, ?2) - started_at), started_at FROM game_sessions
         ) AS history LEFT JOIN game_profiles p USING (app_id)
         WHERE started >= ?1 AND started < ?2 GROUP BY app_id",
    )?;
    let counts = query.query_map(params![start, now], |row| Ok((row.get::<_, i64>(0)?, row.get(1)?, row.get::<_, i64>(2)?, row.get::<_, bool>(3)?)))?;
    let mut longest_session = 0;
    for row in counts {
        let (app_id, sessions, longest, excluded) = row?;
        if let Some(game) = games.get_mut(&app_id) {
            game.sessions = sessions;
            game.longest = longest;
            if !excluded { longest_session = longest_session.max(longest); }
        }
    }

    let seconds = days.iter().map(|day| day.3).sum();
    let days_played = days.iter().filter(|day| day.3 > 0).count();
    let calendar_days = days.len();
    let first_chart_day = calendar_days.saturating_sub(90);
    let trend = days.into_iter().skip(first_chart_day).map(|(date, _, _, seconds)| Bucket { date, seconds }).collect();
    Ok(Statistics { seconds, calendar_days, longest_session, days_played, games: games.into_values().collect(), granularity: "day", launchers, trend })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data;

    #[test]
    fn counts_overlap_once_and_filters_launchers_without_losing_the_breakdown() {
        let root = std::env::temp_dir().join(format!("nyx-statistics-{}", std::process::id()));
        let path = root.join("statistics.sqlite3");
        let mut connection = data::connect(&path).unwrap();
        let now: i64 = connection.query_row("SELECT unixepoch('2026-12-10 12:00:00', 'utc')", [], |row| row.get(0)).unwrap();
        let epic = data::register_external(&connection, "epic:fixture", None, None).unwrap();
        let steam_session = data::start_session(&connection, 440, now - 300).unwrap();
        data::update_session(&connection, steam_session, 440, now - 300, now - 100).unwrap();
        data::finish_session(&mut connection, steam_session, 440, now - 300).unwrap();
        let concurrent = data::start_session(&connection, 441, now - 250).unwrap();
        data::update_session(&connection, concurrent, 441, now - 250, now - 110).unwrap();
        let epic_session = data::start_session(&connection, epic, now - 200).unwrap();
        data::update_session(&connection, epic_session, epic, now - 200, now - 50).unwrap();
        let all = read(&connection, now, Period::Week, None).unwrap();
        assert_eq!((all.seconds, all.days_played, all.trend.len()), (250, 1, 7));
        assert_eq!(all.games.len(), 3);
        assert_eq!(all.launchers["Steam"], 200);
        let steam = read(&connection, now, Period::Month, Some("Steam")).unwrap();
        assert_eq!((steam.seconds, steam.games.len(), steam.games[0].sessions, steam.games[0].longest), (200, 2, 1, 200));
        assert_eq!(steam.launchers["Epic Games"], 150);
        data::save_profile(&connection, 440, data::GameProfile { exclude_from_total: true, ..Default::default() }).unwrap();
        data::save_profile(&connection, 441, data::GameProfile { exclude_from_total: true, ..Default::default() }).unwrap();
        let all = read(&connection, now, Period::Week, None).unwrap();
        assert_eq!(all.seconds, 150);
        assert_eq!((all.calendar_days, all.longest_session), (7, 150));
        assert_eq!(read(&connection, now, Period::Week, Some("Steam")).unwrap().longest_session, 0);
        assert_eq!(all.launchers["Steam"], 0);
        assert_eq!(data::total_seconds_since(&connection, now - 400).unwrap(), 150);
        assert_eq!(all.games.iter().find(|game| game.app_id == 440).unwrap().seconds, 200);
        assert_eq!(data::game_seconds_since(&connection, 440, now - 400).unwrap(), 200);
        let historical_start = now - 120 * 86_400;
        let historical = data::start_session(&connection, 442, historical_start).unwrap();
        data::update_session(&connection, historical, 442, historical_start, historical_start + 60).unwrap();
        let all_time = read(&connection, now, Period::All, None).unwrap();
        assert_eq!(all_time.trend.len(), 90);
        assert_eq!(all_time.seconds, 210);
        assert_eq!(all_time.trend.iter().map(|day| day.seconds).sum::<i64>(), 150);
        assert_eq!(all_time.launchers["Steam"], 60);
        drop(connection);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
