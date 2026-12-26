use crate::db::{Db, GuildSettings, MovieMetadata, NewMarathon, VoteType};
use crate::marathon::{
    DesiredSchedule, EMOJI_CANCEL, EMOJI_EARLIER, EMOJI_LATER, EMOJI_SUNDAY, format_utc, parse_utc,
};
use crate::reactions::{ApplyOutcome, apply_local_schedule, load_reaction_counts, reactions_open};
use crate::scheduler::announcement_window;
use chrono::Duration;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const TASK_ANNOUNCEMENT: &str = "announcement";

fn settings_for(
    db: &Db,
    guild_id: u64,
    timezone: &str,
    reaction_threshold: u32,
    announce_channel: u64,
    voice_channel: u64,
) -> GuildSettings {
    let mut settings = db.get_or_create_settings(guild_id).unwrap();
    settings.timezone = timezone.to_string();
    settings.reaction_threshold = reaction_threshold;
    settings.movie_announce_channel_id = Some(announce_channel);
    settings.movie_voice_channel_id = Some(voice_channel);
    db.update_settings(&settings).unwrap();
    settings
}

fn seed_film(db: &Db, guild_id: u64, film_id: u64, title: &str, likes: u32, watched: u32) {
    db.upsert_movie(&MovieMetadata {
        film_id,
        title: title.to_string(),
        year: Some("2024".to_string()),
        ..Default::default()
    })
    .unwrap();
    db.add_guild_movie(guild_id, film_id).unwrap();
    for i in 0..likes {
        db.toggle_vote(guild_id, film_id, 10_000 + i as u64, VoteType::Like)
            .unwrap();
    }
    for i in 0..watched {
        db.toggle_vote(guild_id, film_id, 20_000 + i as u64, VoteType::WantToWatch)
            .unwrap();
    }
}

fn create_marathon(
    db: &Db,
    guild_id: u64,
    film_id: u64,
    announce_channel: u64,
    message_id: u64,
    event_id: u64,
    start_at: &str,
    duration_minutes: u32,
) -> i64 {
    db.create_marathon(&NewMarathon {
        guild_id,
        film_id,
        announcement_channel_id: Some(announce_channel),
        announcement_message_id: Some(message_id),
        scheduled_event_id: Some(event_id),
        base_start_at: start_at.to_string(),
        current_start_at: start_at.to_string(),
        duration_minutes,
    })
    .unwrap()
}

#[test]
fn weekly_cycle_announcement_completion_and_next_week() {
    let db = Db::open_in_memory().unwrap();
    const GUILD: u64 = 111;
    let settings = settings_for(&db, GUILD, "Europe/Moscow", 3, 501, 601);
    seed_film(&db, GUILD, 101, "Первый фильм", 2, 1);
    seed_film(&db, GUILD, 102, "Второй фильм", 1, 0);

    // До пятницы 18:00 МСК окно ещё закрыто (прошлый анонс уже после события).
    let before_announce = parse_utc("2026-12-25T14:59:59Z").unwrap();
    assert!(announcement_window(&settings, before_announce).is_none());

    // Пятница 18:05 МСК — планировщик должен выбрать топ-1 и открыть окно.
    let now = parse_utc("2026-12-25T15:05:00Z").unwrap();
    let window = announcement_window(&settings, now).unwrap();
    assert_eq!(format_utc(window.occurrence), "2026-12-25T15:00:00Z");
    assert_eq!(format_utc(window.event_start), "2026-12-26T14:00:00Z");
    assert_eq!(window.run_key, "2026-12-25");

    assert!(
        !db.has_scheduler_run(GUILD, TASK_ANNOUNCEMENT, &window.run_key)
            .unwrap()
    );
    let top = db.top_movies(GUILD).unwrap();
    assert_eq!(top.len(), 2);
    assert_eq!(top[0].film_id, 101);
    assert_eq!((top[0].likes, top[0].watched), (2, 1));

    let marathon_id = create_marathon(
        &db,
        GUILD,
        101,
        settings.movie_announce_channel_id.unwrap(),
        501,
        601,
        &format_utc(window.event_start),
        settings.event_duration_minutes,
    );
    assert!(
        db.record_scheduler_run(GUILD, TASK_ANNOUNCEMENT, &window.run_key, "announced")
            .unwrap()
    );

    // Повторный тик в том же окне не создаёт дубль анонса/марафона.
    assert!(
        db.has_scheduler_run(GUILD, TASK_ANNOUNCEMENT, &window.run_key)
            .unwrap()
    );
    assert!(
        !db.record_scheduler_run(GUILD, TASK_ANNOUNCEMENT, &window.run_key, "duplicate")
            .unwrap()
    );
    let active = db.get_active_marathon(GUILD).unwrap().unwrap();
    assert_eq!(active.id, marathon_id);
    assert_eq!(active.film_id, 101);
    assert_eq!(active.current_start_at, "2026-12-26T14:00:00Z");
    assert_eq!(
        db.get_marathon_by_message(501).unwrap().unwrap().id,
        marathon_id
    );

    // До окончания события (старт + 120 минут) завершение не срабатывает.
    let before_end = parse_utc("2026-12-26T15:59:59Z").unwrap();
    assert!(crate::completion::completion_due(&active, before_end).is_none());
    let end = parse_utc("2026-12-26T16:00:00Z").unwrap();
    assert_eq!(crate::completion::completion_due(&active, end), Some(end));

    let result = db
        .complete_marathon_and_archive(marathon_id, GUILD, 101, &format_utc(end), false)
        .unwrap();
    assert!(result.transitioned);
    assert!(result.archived);
    assert!(db.get_active_marathon(GUILD).unwrap().is_none());

    // Фильм ушёл из /topmovie, голоса сброшены, архив заполнен.
    let top = db.top_movies(GUILD).unwrap();
    assert_eq!(top.len(), 1);
    assert_eq!(top[0].film_id, 102);
    assert_eq!(db.vote_counts(GUILD, 101).unwrap(), (0, 0));
    let library = db.library(GUILD).unwrap();
    assert_eq!(library.len(), 1);
    assert_eq!(library[0].film_id, 101);
    assert_eq!(library[0].likes_count, 2);
    assert_eq!(library[0].watched_count, 1);
    assert_eq!(library[0].watched_at, "2026-12-26T16:00:00Z");

    // Повторная обработка завершения идемпотентна.
    let repeat = db
        .complete_marathon_and_archive(marathon_id, GUILD, 101, &format_utc(end), false)
        .unwrap();
    assert!(!repeat.transitioned);
    assert!(!repeat.archived);
    assert_eq!(db.library(GUILD).unwrap().len(), 1);

    // Следующая пятница открывает новое окно с новым ключом и топ-1 = 102.
    let next_now = parse_utc("2027-01-01T15:05:00Z").unwrap();
    let next_window = announcement_window(&settings, next_now).unwrap();
    assert_eq!(next_window.run_key, "2027-01-01");
    assert_eq!(format_utc(next_window.event_start), "2027-01-02T14:00:00Z");
    assert_eq!(db.top_movies(GUILD).unwrap()[0].film_id, 102);
}

#[test]
fn reactions_combine_day_and_hour_then_cancel_without_archiving() {
    let db = Db::open_in_memory().unwrap();
    const GUILD: u64 = 111;
    let settings = settings_for(&db, GUILD, "Europe/Moscow", 2, 501, 601);
    seed_film(&db, GUILD, 201, "Фильм", 2, 0);
    let marathon_id = create_marathon(&db, GUILD, 201, 501, 701, 801, "2026-12-26T14:00:00Z", 120);
    let before_start = parse_utc("2026-12-25T16:00:00Z").unwrap();
    let active = db.get_active_marathon(GUILD).unwrap().unwrap();
    assert!(reactions_open(&active, before_start));
    assert!(!reactions_open(
        &active,
        parse_utc("2026-12-26T14:00:00Z").unwrap()
    ));

    // Одна реакция 2️⃣ при пороге 2 ничего не меняет.
    db.add_marathon_reaction(marathon_id, 1, EMOJI_SUNDAY)
        .unwrap();
    assert_eq!(
        apply_local_schedule(&db, &active, &settings, before_start).unwrap(),
        ApplyOutcome::Unchanged
    );

    // Вторая реакция 2️⃣ переносит на воскресенье 17:00 МСК.
    db.add_marathon_reaction(marathon_id, 2, EMOJI_SUNDAY)
        .unwrap();
    assert_eq!(
        apply_local_schedule(&db, &active, &settings, before_start).unwrap(),
        ApplyOutcome::Updated {
            new_start: parse_utc("2026-12-27T14:00:00Z").unwrap(),
            status: "rescheduled",
        }
    );
    let active = db.get_active_marathon(GUILD).unwrap().unwrap();
    assert_eq!(active.current_start_at, "2026-12-27T14:00:00Z");
    assert_eq!(active.status, "rescheduled");

    // Добавляем ⬅️ (2 голоса) — воскресенье, 16:00 МСК.
    db.add_marathon_reaction(marathon_id, 1, EMOJI_EARLIER)
        .unwrap();
    db.add_marathon_reaction(marathon_id, 2, EMOJI_EARLIER)
        .unwrap();
    assert_eq!(
        apply_local_schedule(&db, &active, &settings, before_start).unwrap(),
        ApplyOutcome::Updated {
            new_start: parse_utc("2026-12-27T13:00:00Z").unwrap(),
            status: "rescheduled",
        }
    );
    let active = db.get_active_marathon(GUILD).unwrap().unwrap();
    assert_eq!(active.current_start_at, "2026-12-27T13:00:00Z");

    // Снимаем один ⬅️: порог ⬅️ больше не достигнут, а ➡️ (2 голоса) даёт 18:00 МСК.
    db.add_marathon_reaction(marathon_id, 1, EMOJI_LATER)
        .unwrap();
    db.add_marathon_reaction(marathon_id, 2, EMOJI_LATER)
        .unwrap();
    db.remove_marathon_reaction(marathon_id, 1, EMOJI_EARLIER)
        .unwrap();
    assert_eq!(
        apply_local_schedule(&db, &active, &settings, before_start).unwrap(),
        ApplyOutcome::Updated {
            new_start: parse_utc("2026-12-27T15:00:00Z").unwrap(),
            status: "rescheduled",
        }
    );

    // Порог отмены (2) имеет наивысший приоритет, несмотря на другие реакции.
    let active = db.get_active_marathon(GUILD).unwrap().unwrap();
    db.add_marathon_reaction(marathon_id, 1, EMOJI_CANCEL)
        .unwrap();
    assert_eq!(
        apply_local_schedule(&db, &active, &settings, before_start).unwrap(),
        ApplyOutcome::Unchanged
    );
    db.add_marathon_reaction(marathon_id, 2, EMOJI_CANCEL)
        .unwrap();
    assert_eq!(
        apply_local_schedule(&db, &active, &settings, before_start).unwrap(),
        ApplyOutcome::Cancelled
    );

    // Отмена не архивирует фильм и оставляет его в предложке для следующей недели.
    assert!(db.get_active_marathon(GUILD).unwrap().is_none());
    assert_eq!(db.top_movies(GUILD).unwrap()[0].film_id, 201);
    assert!(db.library(GUILD).unwrap().is_empty());
    let complete = db
        .complete_marathon_and_archive(marathon_id, GUILD, 201, "2026-12-27T16:00:00Z", false)
        .unwrap();
    assert!(!complete.transitioned);
    assert!(db.library(GUILD).unwrap().is_empty());

    let counts = load_reaction_counts(&db, marathon_id, 2);
    assert_eq!(counts.cancel, 2);
    assert_eq!(counts.sunday, 2);
    assert_eq!(counts.later, 2);
    assert_eq!(counts.earlier, 1);
    assert!(counts.cancel >= 2);
    assert!(counts.sunday_reached_at.is_some());
    assert!(counts.later_reached_at.is_some());
    assert!(counts.earlier_reached_at.is_none());
}

#[test]
fn reactions_after_event_start_are_ignored_and_manual_finish_archives() {
    let db = Db::open_in_memory().unwrap();
    const GUILD: u64 = 111;
    let settings = settings_for(&db, GUILD, "Europe/Moscow", 1, 501, 601);
    seed_film(&db, GUILD, 301, "Фильм", 1, 0);
    let marathon_id = create_marathon(&db, GUILD, 301, 501, 901, 902, "2026-12-26T14:00:00Z", 120);
    let active = db.get_active_marathon(GUILD).unwrap().unwrap();
    let at_start = parse_utc("2026-12-26T14:00:00Z").unwrap();

    db.add_marathon_reaction(marathon_id, 1, EMOJI_CANCEL)
        .unwrap();
    assert_eq!(
        apply_local_schedule(&db, &active, &settings, at_start).unwrap(),
        ApplyOutcome::Unchanged
    );
    let unchanged = db.get_active_marathon(GUILD).unwrap().unwrap();
    assert_eq!(unchanged.status, "scheduled");
    assert_eq!(unchanged.current_start_at, "2026-12-26T14:00:00Z");

    // Ручное завершение администратором работает до окончания события.
    let result = db
        .complete_marathon_and_archive(marathon_id, GUILD, 301, &format_utc(at_start), true)
        .unwrap();
    assert!(result.transitioned);
    assert!(result.archived);
    assert!(db.get_active_marathon(GUILD).unwrap().is_none());
    let library = db.library(GUILD).unwrap();
    assert_eq!(library.len(), 1);
    assert_eq!(library[0].film_id, 301);
    assert_eq!(library[0].likes_count, 1);
    assert_eq!(library[0].watched_count, 0);
    assert_eq!(library[0].watched_at, "2026-12-26T14:00:00Z");
}

#[test]
fn two_guilds_run_independent_announcements_reactions_and_archives() {
    let db = Db::open_in_memory().unwrap();
    const GUILD_A: u64 = 111;
    const GUILD_B: u64 = 222;
    let settings_a = settings_for(&db, GUILD_A, "Europe/Moscow", 2, 501, 601);
    let settings_b = settings_for(&db, GUILD_B, "Europe/Berlin", 3, 502, 602);

    db.upsert_movie(&MovieMetadata {
        film_id: 201,
        title: "Общий фильм".to_string(),
        year: Some("2024".to_string()),
        ..Default::default()
    })
    .unwrap();
    seed_film(&db, GUILD_A, 201, "Общий фильм", 2, 0);
    seed_film(&db, GUILD_A, 202, "Фильм A", 1, 0);
    seed_film(&db, GUILD_B, 201, "Общий фильм", 1, 0);
    seed_film(&db, GUILD_B, 301, "Фильм B", 3, 0);

    let settings_list = db.list_settings().unwrap();
    assert_eq!(settings_list.len(), 2);
    assert_eq!(settings_list[0].timezone, "Europe/Moscow");
    assert_eq!(settings_list[1].timezone, "Europe/Berlin");

    let now = parse_utc("2026-12-25T17:30:00Z").unwrap();
    let window_a = announcement_window(&settings_a, now).unwrap();
    let window_b = announcement_window(&settings_b, now).unwrap();
    assert_eq!(format_utc(window_a.event_start), "2026-12-26T14:00:00Z");
    assert_eq!(format_utc(window_b.event_start), "2026-12-26T16:00:00Z");

    assert_eq!(db.top_movies(GUILD_A).unwrap()[0].film_id, 201);
    assert_eq!(db.top_movies(GUILD_B).unwrap()[0].film_id, 301);

    let marathon_a = create_marathon(
        &db,
        GUILD_A,
        201,
        501,
        1001,
        1002,
        &format_utc(window_a.event_start),
        120,
    );
    let marathon_b = create_marathon(
        &db,
        GUILD_B,
        301,
        502,
        1003,
        1004,
        &format_utc(window_b.event_start),
        120,
    );
    assert_eq!(
        db.get_marathon_by_message(1001).unwrap().unwrap().guild_id,
        GUILD_A
    );
    assert_eq!(
        db.get_marathon_by_message(1003).unwrap().unwrap().guild_id,
        GUILD_B
    );

    // Реакции в гильдии A меняют только её марафон.
    let active_a = db.get_active_marathon(GUILD_A).unwrap().unwrap();
    let active_b = db.get_active_marathon(GUILD_B).unwrap().unwrap();
    db.add_marathon_reaction(marathon_a, 1, EMOJI_SUNDAY)
        .unwrap();
    db.add_marathon_reaction(marathon_a, 2, EMOJI_SUNDAY)
        .unwrap();
    assert_eq!(
        apply_local_schedule(&db, &active_a, &settings_a, now).unwrap(),
        ApplyOutcome::Updated {
            new_start: parse_utc("2026-12-27T14:00:00Z").unwrap(),
            status: "rescheduled",
        }
    );
    let active_b_after = db.get_active_marathon(GUILD_B).unwrap().unwrap();
    assert_eq!(active_b_after.current_start_at, active_b.current_start_at);
    assert_eq!(active_b_after.status, "scheduled");

    // Завершение в A не затрагивает B.
    let result_a = db
        .complete_marathon_and_archive(marathon_a, GUILD_A, 201, "2026-12-27T16:00:00Z", false)
        .unwrap();
    assert!(result_a.transitioned && result_a.archived);
    assert_eq!(db.library(GUILD_A).unwrap().len(), 1);
    assert_eq!(db.library(GUILD_A).unwrap()[0].film_id, 201);
    assert!(db.library(GUILD_B).unwrap().is_empty());
    assert!(db.get_active_marathon(GUILD_B).unwrap().is_some());
    assert_eq!(db.top_movies(GUILD_A).unwrap()[0].film_id, 202);
    assert_eq!(db.top_movies(GUILD_B).unwrap()[0].film_id, 301);

    let result_b = db
        .complete_marathon_and_archive(marathon_b, GUILD_B, 301, "2026-12-26T18:00:00Z", false)
        .unwrap();
    assert!(result_b.transitioned && result_b.archived);
    assert_eq!(db.library(GUILD_B).unwrap().len(), 1);
    assert_eq!(db.library(GUILD_B).unwrap()[0].film_id, 301);
    assert_eq!(db.library(GUILD_A).unwrap().len(), 1);

    // После удаления 301 в B остаётся общий фильм 201 со своими голосами B.
    let top_b = db.top_movies(GUILD_B).unwrap();
    assert_eq!(top_b.len(), 1);
    assert_eq!(top_b[0].film_id, 201);
    assert_eq!(top_b[0].likes, 1);
    assert_eq!(db.vote_counts(GUILD_B, 201).unwrap(), (0, 1));
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDbFile {
    path: PathBuf,
}

impl TempDbFile {
    fn new() -> Self {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "discord_bot_workflow_{}_{}_{}.db",
            std::process::id(),
            counter,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        Self { path }
    }
}

impl Drop for TempDbFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(self.path.with_extension("db-wal"));
        let _ = std::fs::remove_file(self.path.with_extension("db-shm"));
    }
}

#[test]
fn state_survives_restart_during_week_and_active_marathon() {
    let temp = TempDbFile::new();
    const GUILD: u64 = 111;
    let (settings, marathon_id) = {
        let db = Db::open(&temp.path).unwrap();
        let settings = settings_for(&db, GUILD, "Europe/Moscow", 2, 501, 601);
        seed_film(&db, GUILD, 401, "Фильм", 2, 1);
        let window =
            announcement_window(&settings, parse_utc("2026-12-25T15:05:00Z").unwrap()).unwrap();
        let id = create_marathon(
            &db,
            GUILD,
            401,
            501,
            1101,
            1102,
            &format_utc(window.event_start),
            settings.event_duration_minutes,
        );
        db.update_marathon_service_message(id, Some(1103)).unwrap();
        assert!(
            db.claim_scheduler_run(GUILD, TASK_ANNOUNCEMENT, &window.run_key, "in_progress")
                .unwrap()
        );
        assert!(
            db.finish_scheduler_run(GUILD, TASK_ANNOUNCEMENT, &window.run_key, "announced")
                .unwrap()
        );
        db.add_marathon_reaction(id, 1, EMOJI_SUNDAY).unwrap();
        // Реакция могла прийти прямо перед остановкой бота, но ещё не применилась.
        drop(db);
        (settings, id)
    };

    // Перезапуск посреди недели: состояние настроек, анонса, реакций и запуска сохранено.
    let db = Db::open(&temp.path).unwrap();
    assert_eq!(db.list_settings().unwrap(), vec![settings.clone()]);
    let active = db.get_active_marathon(GUILD).unwrap().unwrap();
    assert_eq!(active.id, marathon_id);
    assert_eq!(active.service_message_id, Some(1103));
    assert_eq!(active.current_start_at, "2026-12-26T14:00:00Z");
    assert_eq!(active.status, "scheduled");
    assert!(
        db.has_scheduler_run(GUILD, TASK_ANNOUNCEMENT, "2026-12-25")
            .unwrap()
    );
    // После перезапуска планировщик не может повторно занять тот же запуск.
    assert!(
        !db.claim_scheduler_run(GUILD, TASK_ANNOUNCEMENT, "2026-12-25", "in_progress")
            .unwrap()
    );
    assert_eq!(
        db.count_marathon_reactions(marathon_id, EMOJI_SUNDAY)
            .unwrap(),
        1
    );
    let counts = load_reaction_counts(&db, marathon_id, 2);
    assert!(counts.sunday_reached_at.is_none());
    assert_eq!(
        crate::marathon::compute_desired_schedule(
            &settings,
            parse_utc(&active.base_start_at).unwrap(),
            &counts
        ),
        DesiredSchedule::Start(parse_utc("2026-12-26T14:00:00Z").unwrap())
    );

    // После перезапуска приходит вторая реакция и переносит марафон.
    let before_start = parse_utc("2026-12-25T16:00:00Z").unwrap();
    db.add_marathon_reaction(marathon_id, 2, EMOJI_SUNDAY)
        .unwrap();
    assert_eq!(
        apply_local_schedule(&db, &active, &settings, before_start).unwrap(),
        ApplyOutcome::Updated {
            new_start: parse_utc("2026-12-27T14:00:00Z").unwrap(),
            status: "rescheduled",
        }
    );
    let rescheduled = db.get_active_marathon(GUILD).unwrap().unwrap();
    assert_eq!(rescheduled.current_start_at, "2026-12-27T14:00:00Z");
    assert_eq!(rescheduled.status, "rescheduled");
    drop(db);

    // Ещё один перезапуск: перенесённое время и активный марафон на месте.
    let db = Db::open(&temp.path).unwrap();
    let active = db.get_active_marathon(GUILD).unwrap().unwrap();
    assert_eq!(active.current_start_at, "2026-12-27T14:00:00Z");
    assert_eq!(active.status, "rescheduled");
    assert!(db.library(GUILD).unwrap().is_empty());

    // Завершение после перезапуска: архив сохраняется между запусками.
    let completed_at = parse_utc("2026-12-27T16:00:00Z").unwrap();
    let result = db
        .complete_marathon_and_archive(marathon_id, GUILD, 401, &format_utc(completed_at), false)
        .unwrap();
    assert!(result.transitioned && result.archived);
    drop(db);

    let db = Db::open(&temp.path).unwrap();
    assert!(db.get_active_marathon(GUILD).unwrap().is_none());
    assert!(db.top_movies(GUILD).unwrap().is_empty());
    assert_eq!(db.vote_counts(GUILD, 401).unwrap(), (0, 0));
    let library = db.library(GUILD).unwrap();
    assert_eq!(library.len(), 1);
    assert_eq!(library[0].film_id, 401);
    assert_eq!(library[0].watched_at, "2026-12-27T16:00:00Z");
    // Повторное открытие не применяет миграции заново и не плодит записи.
    assert_eq!(db.library(GUILD).unwrap().len(), 1);
    assert!(
        db.has_scheduler_run(GUILD, TASK_ANNOUNCEMENT, "2026-12-25")
            .unwrap()
    );
}

#[test]
fn overdue_marathon_is_completed_on_next_startup_tick() {
    let db = Db::open_in_memory().unwrap();
    const GUILD: u64 = 111;
    let settings = settings_for(&db, GUILD, "Europe/Moscow", 3, 501, 601);
    seed_film(&db, GUILD, 501, "Просроченный фильм", 1, 0);
    let marathon_id = create_marathon(
        &db,
        GUILD,
        501,
        501,
        1201,
        1202,
        "2026-12-26T14:00:00Z",
        settings.event_duration_minutes,
    );
    let active = db.get_active_marathon(GUILD).unwrap().unwrap();

    // Бот «лежал» несколько дней: следующий тик далеко после окончания.
    let startup_now = parse_utc("2026-12-29T08:00:00Z").unwrap();
    assert!(announcement_window(&settings, startup_now).is_none());
    let due = crate::completion::completion_due(&active, startup_now).unwrap();
    assert_eq!(format_utc(due), "2026-12-26T16:00:00Z");

    let result = db
        .complete_marathon_and_archive(marathon_id, GUILD, 501, &format_utc(due), false)
        .unwrap();
    assert!(result.transitioned && result.archived);
    assert!(db.get_active_marathon(GUILD).unwrap().is_none());
    assert!(db.top_movies(GUILD).unwrap().is_empty());
    let library = db.library(GUILD).unwrap();
    assert_eq!(library.len(), 1);
    assert_eq!(library[0].film_id, 501);
    assert_eq!(library[0].watched_at, "2026-12-26T16:00:00Z");
    // Archive date is based on the scheduled end, not on the delayed startup time.
    assert_ne!(library[0].watched_at, format_utc(startup_now));
    assert_eq!(
        library[0].watched_at,
        format_utc(parse_utc("2026-12-26T14:00:00Z").unwrap() + Duration::minutes(120))
    );
}

#[test]
fn test_marathon_reactions_do_not_touch_real_schedule_or_archive() {
    let db = Db::open_in_memory().unwrap();
    const GUILD: u64 = 111;
    let settings = settings_for(&db, GUILD, "Europe/Moscow", 2, 501, 601);
    seed_film(&db, GUILD, 601, "Реальный фильм", 3, 0);

    // Реальный марафон создаётся отдельно.
    let real_id = create_marathon(
        &db,
        GUILD,
        601,
        501,
        1301,
        1302,
        "2026-12-26T14:00:00Z",
        settings.event_duration_minutes,
    );

    // Тестовый анонс не занимает активный марафон и не блокирует реальный.
    let test_id = db
        .create_test_marathon(&NewMarathon {
            guild_id: GUILD,
            film_id: 601,
            announcement_channel_id: Some(501),
            announcement_message_id: Some(1303),
            scheduled_event_id: Some(1304),
            base_start_at: "2026-12-26T14:00:00Z".to_string(),
            current_start_at: "2026-12-26T14:00:00Z".to_string(),
            duration_minutes: 120,
        })
        .unwrap();
    assert_eq!(db.get_active_marathon(GUILD).unwrap().unwrap().id, real_id);
    assert_eq!(db.list_active_marathons().unwrap().len(), 1);
    assert_eq!(
        db.get_marathon_by_message(1303).unwrap().unwrap().id,
        test_id
    );
    assert!(db.get_marathon_by_message(1303).unwrap().unwrap().is_test);

    let before_start = parse_utc("2026-12-25T16:00:00Z").unwrap();
    db.add_marathon_reaction(test_id, 1, EMOJI_SUNDAY).unwrap();
    db.add_marathon_reaction(test_id, 2, EMOJI_SUNDAY).unwrap();
    let test_marathon = db.get_marathon_by_message(1303).unwrap().unwrap();
    assert_eq!(
        apply_local_schedule(&db, &test_marathon, &settings, before_start).unwrap(),
        ApplyOutcome::Updated {
            new_start: parse_utc("2026-12-27T14:00:00Z").unwrap(),
            status: "rescheduled",
        }
    );
    assert_eq!(
        db.get_marathon_by_message(1303)
            .unwrap()
            .unwrap()
            .current_start_at,
        "2026-12-27T14:00:00Z"
    );
    // Реальный марафон не изменился.
    let real = db.get_active_marathon(GUILD).unwrap().unwrap();
    assert_eq!(real.current_start_at, "2026-12-26T14:00:00Z");
    assert_eq!(real.status, "scheduled");

    // Завершение тестового марафона невозможно, фильм и голоса остаются.
    let result = db
        .complete_marathon_and_archive(test_id, GUILD, 601, "2026-12-27T16:00:00Z", false)
        .unwrap();
    assert!(!result.transitioned && !result.archived);
    assert!(db.library(GUILD).unwrap().is_empty());
    assert_eq!(db.vote_counts(GUILD, 601).unwrap(), (0, 3));
    assert_eq!(db.top_movies(GUILD).unwrap()[0].film_id, 601);

    // Отмена тестового марафона убирает его из активных тестовых, но не из предложки.
    let test_marathon = db.get_marathon_by_message(1303).unwrap().unwrap();
    db.add_marathon_reaction(test_id, 1, EMOJI_CANCEL).unwrap();
    db.add_marathon_reaction(test_id, 2, EMOJI_CANCEL).unwrap();
    assert_eq!(
        apply_local_schedule(&db, &test_marathon, &settings, before_start).unwrap(),
        ApplyOutcome::Cancelled
    );
    assert!(db.list_active_test_marathons(GUILD).unwrap().is_empty());
    assert_eq!(db.get_active_marathon(GUILD).unwrap().unwrap().id, real_id);
    assert_eq!(db.top_movies(GUILD).unwrap()[0].film_id, 601);
    assert!(db.library(GUILD).unwrap().is_empty());
}

#[test]
fn scheduler_run_claim_blocks_duplicates_and_releases_failed_attempts() {
    let db = Db::open_in_memory().unwrap();
    const GUILD: u64 = 111;
    const KEY: &str = "2026-12-25";

    // Первый процесс/тик занимает запуск атомарно.
    assert!(
        db.claim_scheduler_run(GUILD, TASK_ANNOUNCEMENT, KEY, "in_progress")
            .unwrap()
    );
    // Второй тик или второй процесс не может занять тот же запуск.
    assert!(
        !db.claim_scheduler_run(GUILD, TASK_ANNOUNCEMENT, KEY, "in_progress")
            .unwrap()
    );
    // Пока идёт отправка, освободить чужой запуск нельзя.
    assert!(
        !db.finish_scheduler_run(GUILD, TASK_ANNOUNCEMENT, "other-key", "announced")
            .unwrap()
    );

    // Успешное завершение фиксирует результат и навсегда блокирует повтор.
    assert!(
        db.finish_scheduler_run(GUILD, TASK_ANNOUNCEMENT, KEY, "announced")
            .unwrap()
    );
    assert!(
        !db.release_scheduler_run(GUILD, TASK_ANNOUNCEMENT, KEY)
            .unwrap()
    );
    assert!(
        !db.claim_scheduler_run(GUILD, TASK_ANNOUNCEMENT, KEY, "in_progress")
            .unwrap()
    );

    // Неудачная попытка (например, Discord API недоступен) освобождает запуск для повтора.
    const RETRY_KEY: &str = "2027-01-01";
    assert!(
        db.claim_scheduler_run(GUILD, TASK_ANNOUNCEMENT, RETRY_KEY, "in_progress")
            .unwrap()
    );
    assert!(
        db.release_scheduler_run(GUILD, TASK_ANNOUNCEMENT, RETRY_KEY)
            .unwrap()
    );
    assert!(
        !db.has_scheduler_run(GUILD, TASK_ANNOUNCEMENT, RETRY_KEY)
            .unwrap()
    );
    assert!(
        db.claim_scheduler_run(GUILD, TASK_ANNOUNCEMENT, RETRY_KEY, "in_progress")
            .unwrap()
    );
}
