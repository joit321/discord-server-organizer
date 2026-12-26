#![allow(dead_code)]

use rusqlite::{Connection, OptionalExtension, Row, params};
use serenity::prelude::TypeMapKey;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

pub type DbResult<T> = rusqlite::Result<T>;

/// Ключ для хранения базы данных в `Context::data` serenity.
pub struct DbKey;

impl TypeMapKey for DbKey {
    type Value = Arc<Db>;
}

const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE guild_settings (
    guild_id                    INTEGER PRIMARY KEY,
    voice_announce_channel_id   INTEGER,
    movie_announce_channel_id   INTEGER,
    movie_voice_channel_id      INTEGER,
    crowd_threshold             INTEGER NOT NULL DEFAULT 3,
    game_threshold              INTEGER NOT NULL DEFAULT 2,
    reaction_threshold          INTEGER NOT NULL DEFAULT 3,
    announce_day                INTEGER NOT NULL DEFAULT 5,
    announce_time               TEXT    NOT NULL DEFAULT '18:00',
    event_day                   INTEGER NOT NULL DEFAULT 6,
    event_time                  TEXT    NOT NULL DEFAULT '17:00',
    timezone                    TEXT    NOT NULL DEFAULT 'Europe/Moscow',
    event_duration_minutes      INTEGER NOT NULL DEFAULT 120,
    ping_everyone               INTEGER NOT NULL DEFAULT 1,
    ping_role_id                INTEGER,
    created_at                  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at                  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE TABLE movies (
    film_id             INTEGER PRIMARY KEY,
    title               TEXT    NOT NULL,
    original_title      TEXT,
    year                TEXT,
    description         TEXT,
    rating              TEXT,
    rating_vote_count   INTEGER,
    duration            TEXT,
    countries           TEXT,
    genres              TEXT,
    poster_url          TEXT,
    updated_at          TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE TABLE guild_movies (
    guild_id    INTEGER NOT NULL,
    film_id     INTEGER NOT NULL,
    added_at    TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    selected_for_marathon INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (guild_id, film_id),
    FOREIGN KEY (film_id) REFERENCES movies(film_id) ON DELETE CASCADE
);

CREATE TABLE movie_votes (
    guild_id    INTEGER NOT NULL,
    film_id     INTEGER NOT NULL,
    user_id     INTEGER NOT NULL,
    vote_type   TEXT    NOT NULL CHECK (vote_type IN ('like', 'want_to_watch')),
    created_at  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    PRIMARY KEY (guild_id, film_id, user_id, vote_type),
    FOREIGN KEY (guild_id, film_id) REFERENCES guild_movies(guild_id, film_id) ON DELETE CASCADE
);

CREATE TABLE movie_library (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id        INTEGER NOT NULL,
    film_id         INTEGER NOT NULL,
    watched_at      TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    likes_count     INTEGER NOT NULL DEFAULT 0,
    watched_count   INTEGER NOT NULL DEFAULT 0,
    UNIQUE (guild_id, film_id),
    FOREIGN KEY (film_id) REFERENCES movies(film_id)
);

CREATE TABLE marathons (
    id                          INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id                    INTEGER NOT NULL,
    film_id                     INTEGER NOT NULL,
    announcement_channel_id     INTEGER,
    announcement_message_id     INTEGER,
    scheduled_event_id          INTEGER,
    base_start_at               TEXT    NOT NULL,
    current_start_at            TEXT    NOT NULL,
    duration_minutes            INTEGER NOT NULL DEFAULT 120,
    status                      TEXT    NOT NULL DEFAULT 'scheduled'
                                CHECK (status IN ('scheduled', 'rescheduled', 'cancelled', 'completed')),
    created_at                  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at                  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    completed_at                TEXT,
    FOREIGN KEY (film_id) REFERENCES movies(film_id)
);

CREATE TABLE marathon_reactions (
    marathon_id     INTEGER NOT NULL,
    user_id         INTEGER NOT NULL,
    emoji           TEXT    NOT NULL,
    created_at      TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    PRIMARY KEY (marathon_id, user_id, emoji),
    FOREIGN KEY (marathon_id) REFERENCES marathons(id) ON DELETE CASCADE
);

CREATE INDEX idx_movie_votes_guild_film ON movie_votes (guild_id, film_id);
CREATE INDEX idx_movie_library_guild ON movie_library (guild_id);
CREATE INDEX idx_marathons_guild_status ON marathons (guild_id, status);
CREATE INDEX idx_marathons_message ON marathons (announcement_message_id);
"#,
    r#"
CREATE TABLE scheduler_runs (
    guild_id    INTEGER NOT NULL,
    task        TEXT    NOT NULL,
    run_key     TEXT    NOT NULL,
    result      TEXT,
    created_at  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    PRIMARY KEY (guild_id, task, run_key)
);

ALTER TABLE marathons ADD COLUMN service_message_id INTEGER;
"#,
    r#"
ALTER TABLE marathons ADD COLUMN manual_completed INTEGER NOT NULL DEFAULT 0;
"#,
    r#"
ALTER TABLE marathons ADD COLUMN is_test INTEGER NOT NULL DEFAULT 0;
"#,
];

pub struct Db {
    conn: Mutex<Connection>,
}

impl Db {
    pub fn open(path: impl AsRef<Path>) -> DbResult<Self> {
        let mut conn = Connection::open(path)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        Self::migrate(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn open_in_memory() -> DbResult<Self> {
        let mut conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        Self::migrate(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn migrate(conn: &mut Connection) -> DbResult<()> {
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS schema_migrations (
                version     INTEGER PRIMARY KEY,
                applied_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
            );
            "#,
        )?;

        let current_version: i64 = conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?;

        for (index, sql) in MIGRATIONS.iter().enumerate() {
            let version = (index + 1) as i64;
            if version <= current_version {
                continue;
            }

            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.execute(
                "INSERT INTO schema_migrations (version) VALUES (?1)",
                params![version],
            )?;
            tx.commit()?;
        }

        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|err| err.into_inner())
    }

    // ---------- Настройки гильдии ----------

    pub fn get_or_create_settings(&self, guild_id: u64) -> DbResult<GuildSettings> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR IGNORE INTO guild_settings (guild_id) VALUES (?1)",
            params![guild_id as i64],
        )?;
        conn.query_row(
            "SELECT guild_id,
                    voice_announce_channel_id,
                    movie_announce_channel_id,
                    movie_voice_channel_id,
                    crowd_threshold,
                    game_threshold,
                    reaction_threshold,
                    announce_day,
                    announce_time,
                    event_day,
                    event_time,
                    timezone,
                    event_duration_minutes,
                    ping_everyone,
                    ping_role_id
             FROM guild_settings
             WHERE guild_id = ?1",
            params![guild_id as i64],
            row_to_settings,
        )
    }

    pub fn update_settings(&self, settings: &GuildSettings) -> DbResult<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE guild_settings SET
                voice_announce_channel_id = ?2,
                movie_announce_channel_id = ?3,
                movie_voice_channel_id = ?4,
                crowd_threshold = ?5,
                game_threshold = ?6,
                reaction_threshold = ?7,
                announce_day = ?8,
                announce_time = ?9,
                event_day = ?10,
                event_time = ?11,
                timezone = ?12,
                event_duration_minutes = ?13,
                ping_everyone = ?14,
                ping_role_id = ?15,
                updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE guild_id = ?1",
            params![
                settings.guild_id as i64,
                settings.voice_announce_channel_id.map(|v| v as i64),
                settings.movie_announce_channel_id.map(|v| v as i64),
                settings.movie_voice_channel_id.map(|v| v as i64),
                settings.crowd_threshold as i64,
                settings.game_threshold as i64,
                settings.reaction_threshold as i64,
                settings.announce_day as i64,
                settings.announce_time,
                settings.event_day as i64,
                settings.event_time,
                settings.timezone,
                settings.event_duration_minutes as i64,
                settings.ping_everyone as i64,
                settings.ping_role_id.map(|v| v as i64),
            ],
        )?;
        Ok(())
    }

    pub fn list_settings(&self) -> DbResult<Vec<GuildSettings>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT guild_id,
                    voice_announce_channel_id,
                    movie_announce_channel_id,
                    movie_voice_channel_id,
                    crowd_threshold,
                    game_threshold,
                    reaction_threshold,
                    announce_day,
                    announce_time,
                    event_day,
                    event_time,
                    timezone,
                    event_duration_minutes,
                    ping_everyone,
                    ping_role_id
             FROM guild_settings
             ORDER BY guild_id ASC",
        )?;
        let rows = stmt.query_map([], row_to_settings)?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    // ---------- Фильмы и глобальный справочник ----------

    pub fn upsert_movie(&self, movie: &MovieMetadata) -> DbResult<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO movies (
                film_id, title, original_title, year, description, rating,
                rating_vote_count, duration, countries, genres, poster_url, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
                       strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
             ON CONFLICT(film_id) DO UPDATE SET
                title = excluded.title,
                original_title = excluded.original_title,
                year = excluded.year,
                description = excluded.description,
                rating = excluded.rating,
                rating_vote_count = excluded.rating_vote_count,
                duration = excluded.duration,
                countries = excluded.countries,
                genres = excluded.genres,
                poster_url = excluded.poster_url,
                updated_at = excluded.updated_at",
            params![
                movie.film_id as i64,
                movie.title,
                movie.original_title,
                movie.year,
                movie.description,
                movie.rating,
                movie.rating_vote_count.map(|v| v as i64),
                movie.duration,
                movie.countries,
                movie.genres,
                movie.poster_url,
            ],
        )?;
        Ok(())
    }

    pub fn movie_exists(&self, film_id: u64) -> DbResult<bool> {
        let conn = self.lock();
        let exists: i64 = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM movies WHERE film_id = ?1)",
            params![film_id as i64],
            |row| row.get(0),
        )?;
        Ok(exists != 0)
    }

    pub fn get_movie(&self, film_id: u64) -> DbResult<Option<MovieMetadata>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT film_id, title, original_title, year, description, rating,
                    rating_vote_count, duration, countries, genres, poster_url
             FROM movies
             WHERE film_id = ?1",
            params![film_id as i64],
            |row| {
                Ok(MovieMetadata {
                    film_id: row.get::<_, i64>(0)? as u64,
                    title: row.get(1)?,
                    original_title: row.get(2)?,
                    year: row.get(3)?,
                    description: row.get(4)?,
                    rating: row.get(5)?,
                    rating_vote_count: row.get::<_, Option<i64>>(6)?.map(|v| v as u64),
                    duration: row.get(7)?,
                    countries: row.get(8)?,
                    genres: row.get(9)?,
                    poster_url: row.get(10)?,
                })
            },
        )
        .optional()
    }

    pub fn add_guild_movie(&self, guild_id: u64, film_id: u64) -> DbResult<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR IGNORE INTO guild_movies (guild_id, film_id) VALUES (?1, ?2)",
            params![guild_id as i64, film_id as i64],
        )?;
        Ok(())
    }

    // ---------- Голоса за фильмы ----------

    /// Переключает голос пользователя. Возвращает `None`, если фильм отсутствует
    /// в справочнике, иначе `Some(true)`, если голос добавлен, и `Some(false)`, если снят.
    pub fn toggle_vote(
        &self,
        guild_id: u64,
        film_id: u64,
        user_id: u64,
        vote: VoteType,
    ) -> DbResult<Option<bool>> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;

        let movie_exists: i64 = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM movies WHERE film_id = ?1)",
            params![film_id as i64],
            |row| row.get(0),
        )?;
        if movie_exists == 0 {
            return Ok(None);
        }

        tx.execute(
            "INSERT OR IGNORE INTO guild_movies (guild_id, film_id) VALUES (?1, ?2)",
            params![guild_id as i64, film_id as i64],
        )?;

        let deleted = tx.execute(
            "DELETE FROM movie_votes
             WHERE guild_id = ?1 AND film_id = ?2 AND user_id = ?3 AND vote_type = ?4",
            params![
                guild_id as i64,
                film_id as i64,
                user_id as i64,
                vote.as_str()
            ],
        )?;

        let added = if deleted > 0 {
            false
        } else {
            tx.execute(
                "INSERT INTO movie_votes (guild_id, film_id, user_id, vote_type)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    guild_id as i64,
                    film_id as i64,
                    user_id as i64,
                    vote.as_str()
                ],
            )?;
            true
        };

        tx.commit()?;
        Ok(Some(added))
    }

    /// Возвращает `(хочу посмотреть, нравится)` для фильма в гильдии.
    pub fn vote_counts(&self, guild_id: u64, film_id: u64) -> DbResult<(u32, u32)> {
        let conn = self.lock();
        let (watched, likes): (i64, i64) = conn.query_row(
            "SELECT
                COALESCE(SUM(CASE WHEN vote_type = 'want_to_watch' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN vote_type = 'like' THEN 1 ELSE 0 END), 0)
             FROM movie_votes
             WHERE guild_id = ?1 AND film_id = ?2",
            params![guild_id as i64, film_id as i64],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((watched as u32, likes as u32))
    }

    /// Активная предложка гильдии, отсортированная как в `/topmovie`:
    /// по лайкам (убывание), затем по «хочу посмотреть» (убывание).
    pub fn top_movies(&self, guild_id: u64) -> DbResult<Vec<MovieWithVotes>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT m.film_id,
                    m.title,
                    m.year,
                    SUM(CASE WHEN v.vote_type = 'want_to_watch' THEN 1 ELSE 0 END) AS watched,
                    SUM(CASE WHEN v.vote_type = 'like' THEN 1 ELSE 0 END) AS likes
             FROM guild_movies gm
             JOIN movies m ON m.film_id = gm.film_id
             JOIN movie_votes v ON v.guild_id = gm.guild_id AND v.film_id = gm.film_id
             WHERE gm.guild_id = ?1
             GROUP BY m.film_id, m.title, m.year
             ORDER BY likes DESC, watched DESC, m.title COLLATE NOCASE ASC, m.film_id ASC",
        )?;

        let rows = stmt.query_map(params![guild_id as i64], |row| {
            Ok(MovieWithVotes {
                film_id: row.get::<_, i64>(0)? as u64,
                title: row.get(1)?,
                year: row.get(2)?,
                watched: row.get::<_, i64>(3)? as u32,
                likes: row.get::<_, i64>(4)? as u32,
            })
        })?;

        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    // ---------- Кино-библиотека (архив) ----------

    /// Переносит фильм из активной предложки в архив, удаляя его голоса.
    /// Возвращает `true`, если запись в архиве была создана.
    pub fn archive_movie(&self, guild_id: u64, film_id: u64, watched_at: &str) -> DbResult<bool> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let inserted = archive_movie_in_tx(&tx, guild_id, film_id, watched_at)?;
        tx.commit()?;
        Ok(inserted)
    }

    pub fn library(&self, guild_id: u64) -> DbResult<Vec<LibraryMovie>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT m.film_id, m.title, m.year, m.poster_url,
                    l.watched_at, l.likes_count, l.watched_count
             FROM movie_library l
             JOIN movies m ON m.film_id = l.film_id
             WHERE l.guild_id = ?1
             ORDER BY l.watched_at DESC, l.id DESC",
        )?;

        let rows = stmt.query_map(params![guild_id as i64], |row| {
            Ok(LibraryMovie {
                film_id: row.get::<_, i64>(0)? as u64,
                title: row.get(1)?,
                year: row.get(2)?,
                poster_url: row.get(3)?,
                watched_at: row.get(4)?,
                likes_count: row.get::<_, i64>(5)? as u32,
                watched_count: row.get::<_, i64>(6)? as u32,
            })
        })?;

        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    // ---------- Киномарафоны ----------

    pub fn create_marathon(&self, marathon: &NewMarathon) -> DbResult<i64> {
        self.insert_marathon(marathon, false)
    }

    /// Создаёт тестовый киномарафон: он участвует в обработке реакций,
    /// но не блокирует планировщик и не попадает в архив.
    pub fn create_test_marathon(&self, marathon: &NewMarathon) -> DbResult<i64> {
        self.insert_marathon(marathon, true)
    }

    fn insert_marathon(&self, marathon: &NewMarathon, is_test: bool) -> DbResult<i64> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO marathons (
                guild_id, film_id, announcement_channel_id, announcement_message_id,
                scheduled_event_id, base_start_at, current_start_at, duration_minutes, is_test
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                marathon.guild_id as i64,
                marathon.film_id as i64,
                marathon.announcement_channel_id.map(|v| v as i64),
                marathon.announcement_message_id.map(|v| v as i64),
                marathon.scheduled_event_id.map(|v| v as i64),
                marathon.base_start_at,
                marathon.current_start_at,
                marathon.duration_minutes as i64,
                i64::from(is_test),
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn get_active_marathon(&self, guild_id: u64) -> DbResult<Option<Marathon>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT id, guild_id, film_id, announcement_channel_id,
                    announcement_message_id, scheduled_event_id,
                    base_start_at, current_start_at, duration_minutes, status,
                    service_message_id, is_test
             FROM marathons
             WHERE guild_id = ?1 AND status IN ('scheduled', 'rescheduled')
               AND is_test = 0
             ORDER BY id DESC
             LIMIT 1",
            params![guild_id as i64],
            row_to_marathon,
        )
        .optional()
    }

    pub fn get_marathon_by_message(&self, message_id: u64) -> DbResult<Option<Marathon>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT id, guild_id, film_id, announcement_channel_id,
                    announcement_message_id, scheduled_event_id,
                    base_start_at, current_start_at, duration_minutes, status,
                    service_message_id, is_test
             FROM marathons
             WHERE announcement_message_id = ?1
               AND status IN ('scheduled', 'rescheduled')
             ORDER BY id DESC
             LIMIT 1",
            params![message_id as i64],
            row_to_marathon,
        )
        .optional()
    }

    pub fn list_active_marathons(&self) -> DbResult<Vec<Marathon>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, guild_id, film_id, announcement_channel_id,
                    announcement_message_id, scheduled_event_id,
                    base_start_at, current_start_at, duration_minutes, status,
                    service_message_id, is_test
             FROM marathons
             WHERE status IN ('scheduled', 'rescheduled')
               AND is_test = 0
             ORDER BY id ASC",
        )?;
        let rows = stmt.query_map([], row_to_marathon)?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    pub fn list_active_test_marathons(&self, guild_id: u64) -> DbResult<Vec<Marathon>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, guild_id, film_id, announcement_channel_id,
                    announcement_message_id, scheduled_event_id,
                    base_start_at, current_start_at, duration_minutes, status,
                    service_message_id, is_test
             FROM marathons
             WHERE guild_id = ?1
               AND status IN ('scheduled', 'rescheduled')
               AND is_test = 1
             ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![guild_id as i64], row_to_marathon)?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    /// Атомарно завершает активный киномарафон и переносит фильм в архив.
    pub fn complete_marathon_and_archive(
        &self,
        marathon_id: i64,
        guild_id: u64,
        film_id: u64,
        completed_at: &str,
        manual: bool,
    ) -> DbResult<CompletionResult> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let updated = tx.execute(
            "UPDATE marathons
             SET status = 'completed',
                 completed_at = ?2,
                 updated_at = ?2,
                 manual_completed = ?3
             WHERE id = ?1 AND status IN ('scheduled', 'rescheduled') AND is_test = 0",
            params![marathon_id, completed_at, i64::from(manual)],
        )?;
        if updated == 0 {
            return Ok(CompletionResult {
                transitioned: false,
                archived: false,
            });
        }
        let archived = archive_movie_in_tx(&tx, guild_id, film_id, completed_at)?;
        tx.commit()?;
        Ok(CompletionResult {
            transitioned: true,
            archived,
        })
    }

    pub fn update_marathon_service_message(
        &self,
        marathon_id: i64,
        message_id: Option<u64>,
    ) -> DbResult<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE marathons
             SET service_message_id = ?2,
                 updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE id = ?1",
            params![marathon_id, message_id.map(|v| v as i64)],
        )?;
        Ok(())
    }

    pub fn has_scheduler_run(&self, guild_id: u64, task: &str, run_key: &str) -> DbResult<bool> {
        let conn = self.lock();
        let exists: i64 = conn.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM scheduler_runs
                WHERE guild_id = ?1 AND task = ?2 AND run_key = ?3
             )",
            params![guild_id as i64, task, run_key],
            |row| row.get(0),
        )?;
        Ok(exists != 0)
    }

    pub fn record_scheduler_run(
        &self,
        guild_id: u64,
        task: &str,
        run_key: &str,
        result: &str,
    ) -> DbResult<bool> {
        let conn = self.lock();
        let changed = conn.execute(
            "INSERT OR IGNORE INTO scheduler_runs (guild_id, task, run_key, result)
             VALUES (?1, ?2, ?3, ?4)",
            params![guild_id as i64, task, run_key, result],
        )?;
        Ok(changed > 0)
    }

    /// Атомарно занимает запуск планировщика до любых сетевых запросов.
    /// Возвращает `false`, если запуск уже был занят/выполнен (в том числе
    /// другим процессом или до перезапуска). Это исключает дубли анонсов и событий.
    pub fn claim_scheduler_run(
        &self,
        guild_id: u64,
        task: &str,
        run_key: &str,
        result: &str,
    ) -> DbResult<bool> {
        self.record_scheduler_run(guild_id, task, run_key, result)
    }

    /// Обновляет результат уже занятого запуска планировщика.
    pub fn finish_scheduler_run(
        &self,
        guild_id: u64,
        task: &str,
        run_key: &str,
        result: &str,
    ) -> DbResult<bool> {
        let conn = self.lock();
        let changed = conn.execute(
            "UPDATE scheduler_runs
             SET result = ?4
             WHERE guild_id = ?1 AND task = ?2 AND run_key = ?3",
            params![guild_id as i64, task, run_key, result],
        )?;
        Ok(changed > 0)
    }

    /// Освобождает незавершённый запуск, чтобы планировщик мог повторить
    /// попытку на следующем тике (например, после ошибки отправки сообщения).
    pub fn release_scheduler_run(
        &self,
        guild_id: u64,
        task: &str,
        run_key: &str,
    ) -> DbResult<bool> {
        let conn = self.lock();
        let changed = conn.execute(
            "DELETE FROM scheduler_runs
             WHERE guild_id = ?1 AND task = ?2 AND run_key = ?3 AND result = 'in_progress'",
            params![guild_id as i64, task, run_key],
        )?;
        Ok(changed > 0)
    }

    pub fn update_marathon_start(
        &self,
        marathon_id: i64,
        current_start_at: &str,
        status: &str,
    ) -> DbResult<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE marathons
             SET current_start_at = ?2,
                 status = ?3,
                 updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE id = ?1",
            params![marathon_id, current_start_at, status],
        )?;
        Ok(())
    }

    pub fn cancel_marathon(&self, marathon_id: i64) -> DbResult<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE marathons
             SET status = 'cancelled',
                 updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE id = ?1 AND status IN ('scheduled', 'rescheduled')",
            params![marathon_id],
        )?;
        Ok(())
    }

    pub fn complete_marathon(&self, marathon_id: i64) -> DbResult<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE marathons
             SET status = 'completed',
                 completed_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now'),
                 updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE id = ?1 AND status IN ('scheduled', 'rescheduled')",
            params![marathon_id],
        )?;
        Ok(())
    }

    // ---------- Реакции под анонсом ----------

    pub fn add_marathon_reaction(
        &self,
        marathon_id: i64,
        user_id: u64,
        emoji: &str,
    ) -> DbResult<bool> {
        let conn = self.lock();
        let changed = conn.execute(
            "INSERT OR IGNORE INTO marathon_reactions (marathon_id, user_id, emoji)
             VALUES (?1, ?2, ?3)",
            params![marathon_id, user_id as i64, emoji],
        )?;
        Ok(changed > 0)
    }

    pub fn remove_marathon_reaction(
        &self,
        marathon_id: i64,
        user_id: u64,
        emoji: &str,
    ) -> DbResult<bool> {
        let conn = self.lock();
        let changed = conn.execute(
            "DELETE FROM marathon_reactions
             WHERE marathon_id = ?1 AND user_id = ?2 AND emoji = ?3",
            params![marathon_id, user_id as i64, emoji],
        )?;
        Ok(changed > 0)
    }

    pub fn count_marathon_reactions(&self, marathon_id: i64, emoji: &str) -> DbResult<u32> {
        let conn = self.lock();
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM marathon_reactions
             WHERE marathon_id = ?1 AND emoji = ?2",
            params![marathon_id, emoji],
            |row| row.get(0),
        )?;
        Ok(count as u32)
    }

    /// Момент, когда количество одинаковых реакций достигло порога (для приоритета 1️⃣/2️⃣).
    pub fn marathon_reaction_reached_at(
        &self,
        marathon_id: i64,
        emoji: &str,
        threshold: u32,
    ) -> DbResult<Option<String>> {
        let offset = threshold.max(1).saturating_sub(1) as i64;
        let conn = self.lock();
        conn.query_row(
            "SELECT created_at FROM marathon_reactions
             WHERE marathon_id = ?1 AND emoji = ?2
             ORDER BY created_at ASC, rowid ASC
             LIMIT 1 OFFSET ?3",
            params![marathon_id, emoji, offset],
            |row| row.get(0),
        )
        .optional()
    }
}

// ---------- Модели данных ----------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildSettings {
    pub guild_id: u64,
    pub voice_announce_channel_id: Option<u64>,
    pub movie_announce_channel_id: Option<u64>,
    pub movie_voice_channel_id: Option<u64>,
    pub crowd_threshold: u32,
    pub game_threshold: u32,
    pub reaction_threshold: u32,
    pub announce_day: u8,
    pub announce_time: String,
    pub event_day: u8,
    pub event_time: String,
    pub timezone: String,
    pub event_duration_minutes: u32,
    pub ping_everyone: bool,
    pub ping_role_id: Option<u64>,
}

impl GuildSettings {
    pub fn defaults(guild_id: u64) -> Self {
        Self {
            guild_id,
            voice_announce_channel_id: None,
            movie_announce_channel_id: None,
            movie_voice_channel_id: None,
            crowd_threshold: 3,
            game_threshold: 2,
            reaction_threshold: 3,
            announce_day: 5, // пятница (ISO: 1 = пн ... 7 = вс)
            announce_time: "18:00".to_string(),
            event_day: 6, // суббота
            event_time: "17:00".to_string(),
            timezone: "Europe/Moscow".to_string(),
            event_duration_minutes: 120,
            ping_everyone: true,
            ping_role_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MovieMetadata {
    pub film_id: u64,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<String>,
    pub description: Option<String>,
    pub rating: Option<String>,
    pub rating_vote_count: Option<u64>,
    pub duration: Option<String>,
    pub countries: Option<String>,
    pub genres: Option<String>,
    pub poster_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovieWithVotes {
    pub film_id: u64,
    pub title: String,
    pub year: Option<String>,
    pub watched: u32,
    pub likes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryMovie {
    pub film_id: u64,
    pub title: String,
    pub year: Option<String>,
    pub poster_url: Option<String>,
    pub watched_at: String,
    pub likes_count: u32,
    pub watched_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoteType {
    Like,
    WantToWatch,
}

impl VoteType {
    pub fn as_str(self) -> &'static str {
        match self {
            VoteType::Like => "like",
            VoteType::WantToWatch => "want_to_watch",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMarathon {
    pub guild_id: u64,
    pub film_id: u64,
    pub announcement_channel_id: Option<u64>,
    pub announcement_message_id: Option<u64>,
    pub scheduled_event_id: Option<u64>,
    pub base_start_at: String,
    pub current_start_at: String,
    pub duration_minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marathon {
    pub id: i64,
    pub guild_id: u64,
    pub film_id: u64,
    pub announcement_channel_id: Option<u64>,
    pub announcement_message_id: Option<u64>,
    pub scheduled_event_id: Option<u64>,
    pub base_start_at: String,
    pub current_start_at: String,
    pub duration_minutes: u32,
    pub status: String,
    pub service_message_id: Option<u64>,
    pub is_test: bool,
}

pub struct CompletionResult {
    pub transitioned: bool,
    pub archived: bool,
}

fn archive_movie_in_tx(
    tx: &rusqlite::Transaction<'_>,
    guild_id: u64,
    film_id: u64,
    watched_at: &str,
) -> DbResult<bool> {
    let exists: i64 = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM movies WHERE film_id = ?1)",
        params![film_id as i64],
        |row| row.get(0),
    )?;
    if exists == 0 {
        return Ok(false);
    }

    let (watched_count, likes_count): (i64, i64) = tx.query_row(
        "SELECT
            COALESCE(SUM(CASE WHEN vote_type = 'want_to_watch' THEN 1 ELSE 0 END), 0),
            COALESCE(SUM(CASE WHEN vote_type = 'like' THEN 1 ELSE 0 END), 0)
         FROM movie_votes
         WHERE guild_id = ?1 AND film_id = ?2",
        params![guild_id as i64, film_id as i64],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;

    let inserted = tx.execute(
        "INSERT OR IGNORE INTO movie_library
            (guild_id, film_id, watched_at, likes_count, watched_count)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            guild_id as i64,
            film_id as i64,
            watched_at,
            likes_count,
            watched_count
        ],
    )?;

    tx.execute(
        "DELETE FROM movie_votes WHERE guild_id = ?1 AND film_id = ?2",
        params![guild_id as i64, film_id as i64],
    )?;
    tx.execute(
        "DELETE FROM guild_movies WHERE guild_id = ?1 AND film_id = ?2",
        params![guild_id as i64, film_id as i64],
    )?;

    Ok(inserted > 0)
}

fn opt_u64(row: &Row<'_>, idx: usize) -> rusqlite::Result<Option<u64>> {
    Ok(row.get::<_, Option<i64>>(idx)?.map(|v| v as u64))
}

fn row_to_settings(row: &Row<'_>) -> rusqlite::Result<GuildSettings> {
    Ok(GuildSettings {
        guild_id: row.get::<_, i64>(0)? as u64,
        voice_announce_channel_id: opt_u64(row, 1)?,
        movie_announce_channel_id: opt_u64(row, 2)?,
        movie_voice_channel_id: opt_u64(row, 3)?,
        crowd_threshold: row.get::<_, i64>(4)? as u32,
        game_threshold: row.get::<_, i64>(5)? as u32,
        reaction_threshold: row.get::<_, i64>(6)? as u32,
        announce_day: row.get::<_, i64>(7)? as u8,
        announce_time: row.get(8)?,
        event_day: row.get::<_, i64>(9)? as u8,
        event_time: row.get(10)?,
        timezone: row.get(11)?,
        event_duration_minutes: row.get::<_, i64>(12)? as u32,
        ping_everyone: row.get::<_, i64>(13)? != 0,
        ping_role_id: opt_u64(row, 14)?,
    })
}

fn row_to_marathon(row: &Row<'_>) -> rusqlite::Result<Marathon> {
    Ok(Marathon {
        id: row.get(0)?,
        guild_id: row.get::<_, i64>(1)? as u64,
        film_id: row.get::<_, i64>(2)? as u64,
        announcement_channel_id: opt_u64(row, 3)?,
        announcement_message_id: opt_u64(row, 4)?,
        scheduled_event_id: opt_u64(row, 5)?,
        base_start_at: row.get(6)?,
        current_start_at: row.get(7)?,
        duration_minutes: row.get::<_, i64>(8)? as u32,
        status: row.get(9)?,
        service_message_id: opt_u64(row, 10)?,
        is_test: row.get::<_, i64>(11)? != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUILD_A: u64 = 111;
    const GUILD_B: u64 = 222;

    fn movie(id: u64, title: &str) -> MovieMetadata {
        MovieMetadata {
            film_id: id,
            title: title.to_string(),
            year: Some("2020".to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn migrations_are_applied_once() {
        let db = Db::open_in_memory().unwrap();
        {
            let conn = db.lock();
            let version: i64 = conn
                .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(version, 4);
        }
        // Повторный запуск миграций на той же БД не должен падать.
        let mut conn = db.lock();
        Db::migrate(&mut conn).unwrap();
    }

    #[test]
    fn default_settings_are_created_per_guild() {
        let db = Db::open_in_memory().unwrap();
        let a = db.get_or_create_settings(GUILD_A).unwrap();
        let b = db.get_or_create_settings(GUILD_B).unwrap();

        assert_eq!(a, GuildSettings::defaults(GUILD_A));
        assert_eq!(b, GuildSettings::defaults(GUILD_B));
        assert_eq!(a.crowd_threshold, 3);
        assert_eq!(a.game_threshold, 2);
        assert_eq!(a.reaction_threshold, 3);
        assert_eq!(a.announce_time, "18:00");
        assert_eq!(a.event_time, "17:00");
        assert_eq!(a.timezone, "Europe/Moscow");
        assert_eq!(a.event_duration_minutes, 120);
        assert!(a.ping_everyone);

        let mut changed = a.clone();
        changed.crowd_threshold = 7;
        changed.voice_announce_channel_id = Some(999);
        db.update_settings(&changed).unwrap();
        assert_eq!(db.get_or_create_settings(GUILD_A).unwrap(), changed);
        assert_eq!(
            db.get_or_create_settings(GUILD_B).unwrap().crowd_threshold,
            3
        );
    }

    #[test]
    fn votes_toggle_and_are_isolated_by_guild() {
        let db = Db::open_in_memory().unwrap();
        db.upsert_movie(&movie(10, "Фильм")).unwrap();
        db.add_guild_movie(GUILD_A, 10).unwrap();
        db.add_guild_movie(GUILD_B, 10).unwrap();

        assert_eq!(
            db.toggle_vote(GUILD_A, 10, 1, VoteType::Like).unwrap(),
            Some(true)
        );
        assert_eq!(
            db.toggle_vote(GUILD_A, 10, 1, VoteType::WantToWatch)
                .unwrap(),
            Some(true)
        );
        assert_eq!(db.vote_counts(GUILD_A, 10).unwrap(), (1, 1));
        assert_eq!(db.vote_counts(GUILD_B, 10).unwrap(), (0, 0));

        // Повторное нажатие снимает голос.
        assert_eq!(
            db.toggle_vote(GUILD_A, 10, 1, VoteType::Like).unwrap(),
            Some(false)
        );
        assert_eq!(db.vote_counts(GUILD_A, 10).unwrap(), (1, 0));
        assert_eq!(db.vote_counts(GUILD_B, 10).unwrap(), (0, 0));
    }

    #[test]
    fn toggle_vote_on_missing_movie_returns_none() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(
            db.toggle_vote(GUILD_A, 404, 1, VoteType::Like).unwrap(),
            None
        );
        assert!(db.vote_counts(GUILD_A, 404).unwrap() == (0, 0));
    }

    #[test]
    fn top_movies_sorted_by_likes_then_watched_and_filtered_by_guild() {
        let db = Db::open_in_memory().unwrap();
        for (id, title) in [(1, "A"), (2, "B"), (3, "C")] {
            db.upsert_movie(&movie(id, title)).unwrap();
            db.add_guild_movie(GUILD_A, id).unwrap();
        }
        db.upsert_movie(&movie(4, "D")).unwrap();
        db.add_guild_movie(GUILD_B, 4).unwrap();

        // A: 1 лайк, 0 просмотров
        db.toggle_vote(GUILD_A, 1, 10, VoteType::Like).unwrap();
        // B: 1 лайк, 2 просмотра
        db.toggle_vote(GUILD_A, 2, 10, VoteType::WantToWatch)
            .unwrap();
        db.toggle_vote(GUILD_A, 2, 11, VoteType::WantToWatch)
            .unwrap();
        db.toggle_vote(GUILD_A, 2, 10, VoteType::Like).unwrap();
        // C: 0 лайков, 1 просмотр
        db.toggle_vote(GUILD_A, 3, 10, VoteType::WantToWatch)
            .unwrap();
        // D — только в другой гильдии
        db.toggle_vote(GUILD_B, 4, 10, VoteType::Like).unwrap();

        let top = db.top_movies(GUILD_A).unwrap();
        let ids: Vec<u64> = top.iter().map(|m| m.film_id).collect();
        assert_eq!(ids, vec![2, 1, 3]);
        assert_eq!(top[0].likes, 1);
        assert_eq!(top[0].watched, 2);

        let top_b = db.top_movies(GUILD_B).unwrap();
        assert_eq!(top_b.len(), 1);
        assert_eq!(top_b[0].film_id, 4);
    }

    #[test]
    fn movie_without_votes_is_not_in_top() {
        let db = Db::open_in_memory().unwrap();
        db.upsert_movie(&movie(1, "Без голосов")).unwrap();
        db.add_guild_movie(GUILD_A, 1).unwrap();
        assert!(db.top_movies(GUILD_A).unwrap().is_empty());
    }

    #[test]
    fn archive_moves_movie_to_library_and_removes_votes() {
        let db = Db::open_in_memory().unwrap();
        db.upsert_movie(&movie(1, "Фильм")).unwrap();
        db.add_guild_movie(GUILD_A, 1).unwrap();
        db.add_guild_movie(GUILD_B, 1).unwrap();
        db.toggle_vote(GUILD_A, 1, 10, VoteType::Like).unwrap();
        db.toggle_vote(GUILD_A, 1, 11, VoteType::Like).unwrap();
        db.toggle_vote(GUILD_A, 1, 10, VoteType::WantToWatch)
            .unwrap();
        db.toggle_vote(GUILD_B, 1, 10, VoteType::Like).unwrap();

        assert!(
            db.archive_movie(GUILD_A, 1, "2026-12-26T14:00:00Z")
                .unwrap()
        );
        // Повторное архивирование не создаёт дубль.
        assert!(
            !db.archive_movie(GUILD_A, 1, "2026-12-26T14:00:00Z")
                .unwrap()
        );

        assert!(db.top_movies(GUILD_A).unwrap().is_empty());
        assert_eq!(db.vote_counts(GUILD_A, 1).unwrap(), (0, 0));
        // Другая гильдия не затронута.
        assert_eq!(db.vote_counts(GUILD_B, 1).unwrap(), (0, 1));
        assert_eq!(db.top_movies(GUILD_B).unwrap().len(), 1);

        let library = db.library(GUILD_A).unwrap();
        assert_eq!(library.len(), 1);
        assert_eq!(library[0].film_id, 1);
        assert_eq!(library[0].likes_count, 2);
        assert_eq!(library[0].watched_count, 1);
        assert_eq!(library[0].watched_at, "2026-12-26T14:00:00Z");
        assert!(db.library(GUILD_B).unwrap().is_empty());
    }

    #[test]
    fn marathons_and_reactions_crud() {
        let db = Db::open_in_memory().unwrap();
        db.upsert_movie(&movie(1, "Фильм")).unwrap();

        let id = db
            .create_marathon(&NewMarathon {
                guild_id: GUILD_A,
                film_id: 1,
                announcement_channel_id: Some(500),
                announcement_message_id: Some(600),
                scheduled_event_id: Some(700),
                base_start_at: "2026-12-26T14:00:00Z".to_string(),
                current_start_at: "2026-12-26T14:00:00Z".to_string(),
                duration_minutes: 120,
            })
            .unwrap();

        let active = db.get_active_marathon(GUILD_A).unwrap().unwrap();
        assert_eq!(active.id, id);
        assert_eq!(active.status, "scheduled");
        assert!(db.get_active_marathon(GUILD_B).unwrap().is_none());

        db.update_marathon_start(id, "2026-12-27T14:00:00Z", "rescheduled")
            .unwrap();
        let active = db.get_active_marathon(GUILD_A).unwrap().unwrap();
        assert_eq!(active.current_start_at, "2026-12-27T14:00:00Z");
        assert_eq!(active.status, "rescheduled");

        assert!(db.add_marathon_reaction(id, 1, "❌").unwrap());
        assert!(!db.add_marathon_reaction(id, 1, "❌").unwrap());
        assert!(db.add_marathon_reaction(id, 2, "❌").unwrap());
        assert_eq!(db.count_marathon_reactions(id, "❌").unwrap(), 2);
        assert!(db.remove_marathon_reaction(id, 1, "❌").unwrap());
        assert_eq!(db.count_marathon_reactions(id, "❌").unwrap(), 1);

        db.cancel_marathon(id).unwrap();
        assert!(db.get_active_marathon(GUILD_A).unwrap().is_none());

        // Отменённый марафон нельзя завершить и архивировать.
        let result = db
            .complete_marathon_and_archive(id, GUILD_A, 1, "2026-12-26T16:00:00Z", false)
            .unwrap();
        assert!(!result.transitioned);
        assert!(!result.archived);
        assert!(db.library(GUILD_A).unwrap().is_empty());
    }

    #[test]
    fn scheduler_runs_are_idempotent_and_marathons_find_by_message() {
        let db = Db::open_in_memory().unwrap();
        let movie = movie(5, "Фильм");
        db.upsert_movie(&movie).unwrap();
        db.add_guild_movie(GUILD_A, 5).unwrap();
        assert_eq!(db.get_movie(5).unwrap(), Some(movie));

        let id = db
            .create_marathon(&NewMarathon {
                guild_id: GUILD_A,
                film_id: 5,
                announcement_channel_id: Some(400),
                announcement_message_id: Some(401),
                scheduled_event_id: Some(402),
                base_start_at: "2026-12-26T14:00:00Z".to_string(),
                current_start_at: "2026-12-26T14:00:00Z".to_string(),
                duration_minutes: 120,
            })
            .unwrap();
        let by_message = db.get_marathon_by_message(401).unwrap().unwrap();
        assert_eq!(by_message.id, id);
        assert!(db.get_marathon_by_message(999).unwrap().is_none());

        db.update_marathon_service_message(id, Some(777)).unwrap();
        assert_eq!(
            db.get_active_marathon(GUILD_A)
                .unwrap()
                .unwrap()
                .service_message_id,
            Some(777)
        );

        assert!(
            !db.has_scheduler_run(GUILD_A, "announcement", "2026-12-25")
                .unwrap()
        );
        assert!(
            db.record_scheduler_run(GUILD_A, "announcement", "2026-12-25", "announced")
                .unwrap()
        );
        assert!(
            !db.record_scheduler_run(GUILD_A, "announcement", "2026-12-25", "duplicate")
                .unwrap()
        );
        assert!(
            db.has_scheduler_run(GUILD_A, "announcement", "2026-12-25")
                .unwrap()
        );
        assert!(
            !db.has_scheduler_run(GUILD_B, "announcement", "2026-12-25")
                .unwrap()
        );
    }

    #[test]
    fn complete_marathon_and_archive_is_atomic_and_idempotent() {
        let db = Db::open_in_memory().unwrap();
        db.upsert_movie(&movie(7, "Архивный фильм")).unwrap();
        db.add_guild_movie(GUILD_A, 7).unwrap();
        db.add_guild_movie(GUILD_B, 7).unwrap();
        db.toggle_vote(GUILD_A, 7, 1, VoteType::Like).unwrap();
        db.toggle_vote(GUILD_A, 7, 2, VoteType::Like).unwrap();
        db.toggle_vote(GUILD_A, 7, 1, VoteType::WantToWatch)
            .unwrap();
        db.toggle_vote(GUILD_B, 7, 1, VoteType::Like).unwrap();

        let id = db
            .create_marathon(&NewMarathon {
                guild_id: GUILD_A,
                film_id: 7,
                announcement_channel_id: Some(500),
                announcement_message_id: Some(600),
                scheduled_event_id: Some(700),
                base_start_at: "2026-12-26T14:00:00Z".to_string(),
                current_start_at: "2026-12-26T14:00:00Z".to_string(),
                duration_minutes: 120,
            })
            .unwrap();
        assert_eq!(db.list_active_marathons().unwrap().len(), 1);

        let result = db
            .complete_marathon_and_archive(id, GUILD_A, 7, "2026-12-26T16:00:00Z", false)
            .unwrap();
        assert!(result.transitioned);
        assert!(result.archived);

        assert!(db.get_active_marathon(GUILD_A).unwrap().is_none());
        assert!(db.list_active_marathons().unwrap().is_empty());
        assert!(db.top_movies(GUILD_A).unwrap().is_empty());
        assert_eq!(db.vote_counts(GUILD_A, 7).unwrap(), (0, 0));
        // Другая гильдия не затронута.
        assert_eq!(db.vote_counts(GUILD_B, 7).unwrap(), (0, 1));

        let library = db.library(GUILD_A).unwrap();
        assert_eq!(library.len(), 1);
        assert_eq!(library[0].likes_count, 2);
        assert_eq!(library[0].watched_count, 1);
        assert_eq!(library[0].watched_at, "2026-12-26T16:00:00Z");

        // Повторная обработка не дублирует архив и ничего не ломает.
        let repeat = db
            .complete_marathon_and_archive(id, GUILD_A, 7, "2026-12-26T16:05:00Z", false)
            .unwrap();
        assert!(!repeat.transitioned);
        assert!(!repeat.archived);
        assert_eq!(db.library(GUILD_A).unwrap().len(), 1);
        assert_eq!(db.vote_counts(GUILD_B, 7).unwrap(), (0, 1));
    }

    #[test]
    fn test_marathon_is_hidden_from_scheduler_and_not_archived() {
        let db = Db::open_in_memory().unwrap();
        db.upsert_movie(&movie(8, "Тестовый фильм")).unwrap();
        db.add_guild_movie(GUILD_A, 8).unwrap();
        db.toggle_vote(GUILD_A, 8, 1, VoteType::Like).unwrap();

        let id = db
            .create_test_marathon(&NewMarathon {
                guild_id: GUILD_A,
                film_id: 8,
                announcement_channel_id: Some(500),
                announcement_message_id: Some(800),
                scheduled_event_id: Some(900),
                base_start_at: "2026-12-26T14:00:00Z".to_string(),
                current_start_at: "2026-12-26T14:00:00Z".to_string(),
                duration_minutes: 120,
            })
            .unwrap();

        // Тестовый марафон доступен по сообщению, но не как активный марафон гильдии.
        assert!(db.get_active_marathon(GUILD_A).unwrap().is_none());
        assert!(db.list_active_marathons().unwrap().is_empty());
        let by_message = db.get_marathon_by_message(800).unwrap().unwrap();
        assert_eq!(by_message.id, id);
        assert!(by_message.is_test);
        assert_eq!(db.list_active_test_marathons(GUILD_A).unwrap().len(), 1);
        assert!(db.list_active_test_marathons(GUILD_B).unwrap().is_empty());

        // Завершение и архивирование тестового марафона запрещено.
        let result = db
            .complete_marathon_and_archive(id, GUILD_A, 8, "2026-12-26T16:00:00Z", false)
            .unwrap();
        assert!(!result.transitioned);
        assert!(!result.archived);
        assert!(db.library(GUILD_A).unwrap().is_empty());
        assert_eq!(db.vote_counts(GUILD_A, 8).unwrap(), (0, 1));

        // Отмена тестового марафона работает.
        db.cancel_marathon(id).unwrap();
        assert!(db.list_active_test_marathons(GUILD_A).unwrap().is_empty());
        assert!(db.get_marathon_by_message(800).unwrap().is_none());
    }

    #[test]
    fn reaction_reached_at_tracks_threshold_time() {
        let db = Db::open_in_memory().unwrap();
        db.upsert_movie(&movie(6, "Фильм")).unwrap();
        let id = db
            .create_marathon(&NewMarathon {
                guild_id: GUILD_A,
                film_id: 6,
                announcement_channel_id: Some(400),
                announcement_message_id: Some(401),
                scheduled_event_id: None,
                base_start_at: "2026-12-26T14:00:00Z".to_string(),
                current_start_at: "2026-12-26T14:00:00Z".to_string(),
                duration_minutes: 120,
            })
            .unwrap();
        assert!(
            db.marathon_reaction_reached_at(id, "1️⃣", 2)
                .unwrap()
                .is_none()
        );
        db.add_marathon_reaction(id, 10, "1️⃣").unwrap();
        assert!(
            db.marathon_reaction_reached_at(id, "1️⃣", 2)
                .unwrap()
                .is_none()
        );
        db.add_marathon_reaction(id, 11, "1️⃣").unwrap();
        let reached = db.marathon_reaction_reached_at(id, "1️⃣", 2).unwrap();
        assert!(reached.is_some());
    }
}
