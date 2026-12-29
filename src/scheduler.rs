use crate::db::{Db, GuildSettings, MovieMetadata, MovieWithVotes, NewMarathon};
use crate::marathon::{
    ALL_REACTION_EMOJIS, event_start_for_occurrence, format_local_datetime, format_utc,
    latest_announcement_occurrence,
};
use chrono::{DateTime, Duration, Utc};
use chrono_tz::Tz;
use serenity::all::{
    ChannelId, CreateAllowedMentions, CreateEmbed, CreateEmbedFooter, CreateMessage,
    CreateScheduledEvent, GuildId, Http, Message, ReactionType, RoleId, ScheduledEventType,
    Timestamp,
};
use std::collections::HashSet;
use std::sync::{Arc, LazyLock, Mutex};

const TASK_ANNOUNCEMENT: &str = "announcement";
const TICK_SECONDS: u64 = 30;

static WARNED: LazyLock<Mutex<HashSet<(u64, String)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

/// Запускает фоновый планировщик: тик раз в 30 секунд.
pub fn spawn(http: Arc<Http>, db: Arc<Db>, test_guild_id: Option<GuildId>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(TICK_SECONDS));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            run_once(&http, &db, test_guild_id, Utc::now()).await;
        }
    });
}

fn warn_once(guild_id: u64, key: &str, message: &str) {
    let mut warned = WARNED.lock().unwrap_or_else(|err| err.into_inner());
    if warned.insert((guild_id, key.to_string())) {
        crate::log_error!("{message}");
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut result: String = text.chars().take(max_chars).collect();
        result.push('…');
        result
    }
}

fn local_date_key(settings: &GuildSettings, occurrence: DateTime<Utc>) -> String {
    let tz = settings.timezone.parse::<Tz>().unwrap_or(Tz::UTC);
    occurrence.with_timezone(&tz).format("%Y-%m-%d").to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AnnouncementWindow {
    pub occurrence: DateTime<Utc>,
    pub event_start: DateTime<Utc>,
    pub run_key: String,
}

/// Окно публикации анонса: от момента анонса до старта события.
/// Возвращает `None` до наступления ближайшего анонса, после старта события
/// или при некорректных настройках расписания/таймзоны.
pub(crate) fn announcement_window(
    settings: &GuildSettings,
    now_utc: DateTime<Utc>,
) -> Option<AnnouncementWindow> {
    let occurrence = latest_announcement_occurrence(settings, now_utc)?;
    let event_start = event_start_for_occurrence(settings, occurrence)?;
    if event_start <= occurrence || now_utc >= event_start {
        return None;
    }
    Some(AnnouncementWindow {
        occurrence,
        event_start,
        run_key: local_date_key(settings, occurrence),
    })
}

pub async fn run_once(
    http: &Http,
    db: &Db,
    test_guild_id: Option<GuildId>,
    now_utc: DateTime<Utc>,
) {
    process_completions(http, db, test_guild_id, now_utc).await;

    let settings_list = match db.list_settings() {
        Ok(list) => list,
        Err(err) => {
            crate::log_error!("Scheduler: failed to read settings: {err:?}");
            return;
        }
    };

    for settings in settings_list {
        let guild_id = GuildId::new(settings.guild_id);
        if !crate::test_mode::is_allowed(test_guild_id, guild_id) {
            continue;
        }
        process_guild(http, db, &settings, now_utc).await;
    }
}

async fn process_completions(
    http: &Http,
    db: &Db,
    test_guild_id: Option<GuildId>,
    now_utc: DateTime<Utc>,
) {
    let marathons = match db.list_active_marathons() {
        Ok(marathons) => marathons,
        Err(err) => {
            crate::log_error!("Scheduler: failed to read active marathons: {err:?}");
            return;
        }
    };

    for marathon in marathons {
        let guild_id = GuildId::new(marathon.guild_id);
        if !crate::test_mode::is_allowed(test_guild_id, guild_id) {
            continue;
        }
        let Some(completed_at) = crate::completion::completion_due(&marathon, now_utc) else {
            continue;
        };
        let settings = db
            .get_or_create_settings(marathon.guild_id)
            .unwrap_or_else(|err| {
                crate::log_error!("Scheduler: failed to load settings for completion: {err:?}");
                GuildSettings::defaults(marathon.guild_id)
            });
        crate::completion::finish_marathon(http, db, &marathon, &settings, completed_at, false)
            .await;
    }
}

async fn process_guild(http: &Http, db: &Db, settings: &GuildSettings, now_utc: DateTime<Utc>) {
    let Some(window) = announcement_window(settings, now_utc) else {
        return;
    };

    let run_key = window.run_key;
    let event_start = window.event_start;

    // Занимаем запуск в БД ДО отправки сообщения и создания события Discord.
    // При перезапуске/втором процессе повторный анонс и второе событие не появятся.
    match db.claim_scheduler_run(
        settings.guild_id,
        TASK_ANNOUNCEMENT,
        &run_key,
        "in_progress",
    ) {
        Ok(true) => {}
        Ok(false) => return,
        Err(err) => {
            crate::log_error!("Scheduler: failed to claim run: {err:?}");
            return;
        }
    }

    match db.get_active_marathon(settings.guild_id) {
        Ok(Some(_)) => {
            if let Err(err) = db.finish_scheduler_run(
                settings.guild_id,
                TASK_ANNOUNCEMENT,
                &run_key,
                "existing_marathon",
            ) {
                crate::log_error!("Scheduler: failed to record run result: {err:?}");
            }
            return;
        }
        Ok(None) => {}
        Err(err) => {
            crate::log_error!("Scheduler: failed to check active marathon: {err:?}");
            let _ = db.release_scheduler_run(settings.guild_id, TASK_ANNOUNCEMENT, &run_key);
            return;
        }
    }

    let Some(channel_id) = settings.movie_announce_channel_id else {
        warn_once(
            settings.guild_id,
            &format!("channels:{run_key}"),
            &format!(
                "Scheduler: guild {} has no movie announcement channel configured (/settings movie-channel)",
                settings.guild_id
            ),
        );
        let _ = db.release_scheduler_run(settings.guild_id, TASK_ANNOUNCEMENT, &run_key);
        return;
    };
    let channel_id = ChannelId::new(channel_id);

    let top_movies = match db.top_movies(settings.guild_id) {
        Ok(top) => top,
        Err(err) => {
            crate::log_error!("Scheduler: failed to read top movies: {err:?}");
            let _ = db.release_scheduler_run(settings.guild_id, TASK_ANNOUNCEMENT, &run_key);
            return;
        }
    };

    let Some(top_movie) = top_movies.first() else {
        send_empty_announcement(http, db, settings, channel_id, &run_key).await;
        return;
    };

    let Some(voice_channel_id) = settings.movie_voice_channel_id else {
        warn_once(
            settings.guild_id,
            &format!("voice:{run_key}"),
            &format!(
                "Scheduler: guild {} has no movie voice channel configured (/settings movie-voice-channel)",
                settings.guild_id
            ),
        );
        let _ = db.release_scheduler_run(settings.guild_id, TASK_ANNOUNCEMENT, &run_key);
        return;
    };

    let movie = match db.get_movie(top_movie.film_id) {
        Ok(Some(movie)) => movie,
        Ok(None) => {
            crate::log_error!(
                "Scheduler: movie {} is not found in the catalog",
                top_movie.film_id
            );
            let _ = db.release_scheduler_run(settings.guild_id, TASK_ANNOUNCEMENT, &run_key);
            return;
        }
        Err(err) => {
            crate::log_error!("Scheduler: failed to read movie: {err:?}");
            let _ = db.release_scheduler_run(settings.guild_id, TASK_ANNOUNCEMENT, &run_key);
            return;
        }
    };

    let embed = build_announcement_embed(&movie, top_movie, settings, event_start, false);
    let allowed = build_allowed_mentions(settings);
    let message = CreateMessage::new()
        .content(build_announcement_content(settings))
        .embed(embed)
        .allowed_mentions(allowed);

    let sent = match channel_id.send_message(http, message).await {
        Ok(message) => message,
        Err(err) => {
            crate::log_error!(
                "Scheduler: failed to send announcement in guild {}: {err:?}",
                settings.guild_id
            );
            let _ = db.release_scheduler_run(settings.guild_id, TASK_ANNOUNCEMENT, &run_key);
            return;
        }
    };

    add_reactions(http, &sent).await;

    let event_id = match create_discord_event(
        http,
        settings,
        &movie,
        event_start,
        ChannelId::new(voice_channel_id),
        false,
    )
    .await
    {
        Ok(id) => Some(id),
        Err(err) => {
            crate::log_error!(
                "Scheduler: failed to create Discord event in guild {}: {err:?}",
                settings.guild_id
            );
            None
        }
    };

    let marathon = NewMarathon {
        guild_id: settings.guild_id,
        film_id: movie.film_id,
        announcement_channel_id: Some(channel_id.get()),
        announcement_message_id: Some(sent.id.get()),
        scheduled_event_id: event_id,
        base_start_at: format_utc(event_start),
        current_start_at: format_utc(event_start),
        duration_minutes: settings.event_duration_minutes,
    };

    let result = if let Err(err) = db.create_marathon(&marathon) {
        crate::log_error!("Scheduler: failed to save marathon: {err:?}");
        if let Some(event_id) = event_id {
            if let Err(delete_err) = GuildId::new(settings.guild_id)
                .delete_scheduled_event(http, serenity::all::ScheduledEventId::new(event_id))
                .await
            {
                crate::log_error!(
                    "Scheduler: failed to delete orphaned Discord event {event_id}: {delete_err:?}"
                );
            }
        }
        "announcement_db_error"
    } else if event_id.is_some() {
        "announced"
    } else {
        "announced_without_event"
    };

    if let Err(err) =
        db.finish_scheduler_run(settings.guild_id, TASK_ANNOUNCEMENT, &run_key, result)
    {
        crate::log_error!("Scheduler: failed to record run result: {err:?}");
    }
}

async fn send_empty_announcement(
    http: &Http,
    db: &Db,
    settings: &GuildSettings,
    channel_id: ChannelId,
    run_key: &str,
) {
    let embed = CreateEmbed::new()
        .title("🎬 Киномарафон")
        .description(
            "В активной предложке пока нет фильмов, поэтому на этой неделе киномарафон не запланирован.\n\nДобавьте фильм командой `/movie` — он появится в рейтинге `/topmovie` и сможет попасть в следующий анонс.",
        )
        .color(0x95A5A6);

    let message = CreateMessage::new()
        .embed(embed)
        .allowed_mentions(CreateAllowedMentions::new());
    match channel_id.send_message(http, message).await {
        Ok(_) => {
            if let Err(err) =
                db.finish_scheduler_run(settings.guild_id, TASK_ANNOUNCEMENT, run_key, "empty")
            {
                crate::log_error!("Scheduler: failed to record run result: {err:?}");
            }
        }
        Err(err) => {
            crate::log_error!(
                "Scheduler: failed to send empty announcement in guild {}: {err:?}",
                settings.guild_id
            );
            let _ = db.release_scheduler_run(settings.guild_id, TASK_ANNOUNCEMENT, run_key);
        }
    }
}

fn build_announcement_content(settings: &GuildSettings) -> String {
    let mut parts = Vec::new();
    if settings.ping_everyone {
        parts.push("@here".to_string());
    }
    if let Some(role_id) = settings.ping_role_id {
        parts.push(format!("<@&{role_id}>"));
    }
    if parts.is_empty() {
        "🎬 Киномарафон недели!".to_string()
    } else {
        format!("{} 🎬 Киномарафон недели!", parts.join(" "))
    }
}

fn build_allowed_mentions(settings: &GuildSettings) -> CreateAllowedMentions {
    let mut allowed = CreateAllowedMentions::new().everyone(settings.ping_everyone);
    if let Some(role_id) = settings.ping_role_id {
        allowed = allowed.roles(vec![RoleId::new(role_id)]);
    }
    allowed
}

pub(crate) fn build_announcement_embed(
    movie: &MovieMetadata,
    top: &MovieWithVotes,
    settings: &GuildSettings,
    start_utc: DateTime<Utc>,
    is_test: bool,
) -> CreateEmbed {
    let year = movie.year.as_deref().unwrap_or("—");
    let title = if is_test {
        format!("🧪 ТЕСТ: Киномарафон: {} ({})", movie.title, year)
    } else {
        format!("🎬 Киномарафон: {} ({})", movie.title, year)
    };

    let mut description = movie
        .description
        .clone()
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| "Описание отсутствует.".to_string());
    description = truncate_chars(&description, 300);

    let rating = match movie.rating.as_deref() {
        Some(value) if value != "null" && !value.is_empty() => match movie.rating_vote_count {
            Some(votes) => format!("⭐ {value} ({votes} оценок)"),
            None => format!("⭐ {value}"),
        },
        _ => "Нет оценки".to_string(),
    };

    let voice_channel = settings
        .movie_voice_channel_id
        .map(|id| format!("<#{id}>"))
        .unwrap_or_else(|| "не настроен".to_string());

    let schedule = format!(
        "{}\n<t:{}:F>",
        format_local_datetime(settings, start_utc),
        start_utc.timestamp()
    );

    let duration = movie.duration.as_deref().unwrap_or("—");
    let countries = movie.countries.as_deref().unwrap_or("—");
    let genres = movie.genres.as_deref().unwrap_or("—");

    let mut embed = CreateEmbed::new()
        .title(truncate_chars(&title, 256))
        .url(format!("https://kinopoisk.ru/film/{}", movie.film_id))
        .description(description)
        .color(0xFFB347)
        .field("Когда", schedule, false)
        .field("Голосовой канал", voice_channel, true)
        .field(
            "Голоса",
            format!("❤ {} • 👁 {}", top.likes, top.watched),
            true,
        )
        .field("Кинопоиск", rating, true)
        .field("Длительность", duration, true)
        .field("Страна", countries, true)
        .field("Жанры", genres, false)
        .field(
            "Голосование",
            format!(
                "❌ — отменить, 1️⃣ — суббота, 2️⃣ — воскресенье, ⬅️/➡️ — сдвинуть на час. Порог: {} одинаковых реакций.",
                settings.reaction_threshold
            ),
            false,
        );

    if let Some(poster_url) = movie
        .poster_url
        .as_deref()
        .map(|url| url.replace("http://", "https://"))
    {
        embed = embed.thumbnail(poster_url);
    }

    if is_test {
        embed = embed.footer(CreateEmbedFooter::new(
            "🧪 Тестовый анонс: реакции проверяются, но не меняют реальное расписание и архив",
        ));
    }

    embed
}

pub(crate) async fn add_reactions(http: &Http, message: &Message) {
    for emoji in ALL_REACTION_EMOJIS {
        if let Err(err) = message
            .react(http, ReactionType::Unicode(emoji.to_string()))
            .await
        {
            crate::log_error!(
                "Scheduler: failed to add reaction {emoji} to message {}: {err:?}",
                message.id
            );
        }
    }
}

pub(crate) async fn create_discord_event(
    http: &Http,
    settings: &GuildSettings,
    movie: &MovieMetadata,
    start_utc: DateTime<Utc>,
    voice_channel_id: ChannelId,
    is_test: bool,
) -> serenity::Result<u64> {
    let end_utc = start_utc + Duration::minutes(settings.event_duration_minutes as i64);
    let name = if is_test {
        truncate_chars(&format!("🧪 ТЕСТ: Киномарафон: {}", movie.title), 100)
    } else {
        truncate_chars(&format!("Киномарафон: {}", movie.title), 100)
    };
    let description = if is_test {
        truncate_chars(
            &format!(
                "Тестовое событие для проверки анонса и реакций. Фильм «{}» не будет добавлен в архив.",
                movie.title
            ),
            1000,
        )
    } else {
        truncate_chars(
            &format!("Совместный просмотр фильма «{}»", movie.title),
            1000,
        )
    };

    let builder =
        CreateScheduledEvent::new(ScheduledEventType::Voice, name, Timestamp::from(start_utc))
            .channel_id(voice_channel_id)
            .end_time(Timestamp::from(end_utc))
            .description(description);

    let event = GuildId::new(settings.guild_id)
        .create_scheduled_event(http, builder)
        .await?;
    Ok(event.id.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_long_text() {
        assert_eq!(truncate_chars("абв", 5), "абв");
        assert_eq!(truncate_chars("абвгд", 3), "абв…");
    }

    #[test]
    fn ping_content_respects_settings() {
        let mut settings = GuildSettings::defaults(1);
        assert_eq!(
            build_announcement_content(&settings),
            "@here 🎬 Киномарафон недели!"
        );
        settings.ping_everyone = false;
        assert_eq!(
            build_announcement_content(&settings),
            "🎬 Киномарафон недели!"
        );
        settings.ping_role_id = Some(42);
        assert_eq!(
            build_announcement_content(&settings),
            "<@&42> 🎬 Киномарафон недели!"
        );
        settings.ping_everyone = true;
        assert_eq!(
            build_announcement_content(&settings),
            "@here <@&42> 🎬 Киномарафон недели!"
        );
    }

    fn settings(day: u8, time: &str, event_day: u8, event_time: &str) -> GuildSettings {
        let mut settings = GuildSettings::defaults(1);
        settings.timezone = "Europe/Moscow".to_string();
        settings.announce_day = day;
        settings.announce_time = time.to_string();
        settings.event_day = event_day;
        settings.event_time = event_time.to_string();
        settings
    }

    fn utc(value: &str) -> DateTime<Utc> {
        crate::marathon::parse_utc(value).unwrap()
    }

    #[test]
    fn announcement_window_opens_at_announcement_and_closes_at_event_start() {
        let settings = settings(5, "18:00", 6, "17:00");

        // Пятница 17:59 МСК — анонс ещё не наступил, прошлый уже после события.
        assert!(announcement_window(&settings, utc("2026-12-25T14:59:59Z")).is_none());

        // Пятница 18:00 МСК — окно открыто.
        let window = announcement_window(&settings, utc("2026-12-25T15:00:00Z")).unwrap();
        assert_eq!(
            crate::marathon::format_utc(window.occurrence),
            "2026-12-25T15:00:00Z"
        );
        assert_eq!(
            crate::marathon::format_utc(window.event_start),
            "2026-12-26T14:00:00Z"
        );
        assert_eq!(window.run_key, "2026-12-25");

        // Суббота 16:59 МСК — всё ещё можно опубликовать/восстановить анонс.
        assert!(announcement_window(&settings, utc("2026-12-26T13:59:59Z")).is_some());

        // Суббота 17:00 МСК — старт события, окно закрыто.
        assert!(announcement_window(&settings, utc("2026-12-26T14:00:00Z")).is_none());

        // Воскресенье — просроченный анонс не публикуется.
        assert!(announcement_window(&settings, utc("2026-12-27T10:00:00Z")).is_none());
    }

    #[test]
    fn announcement_window_supports_same_day_event_after_announcement() {
        let settings = settings(5, "18:00", 5, "21:00");
        assert!(announcement_window(&settings, utc("2026-12-25T14:59:00Z")).is_none());
        let window = announcement_window(&settings, utc("2026-12-25T15:00:00Z")).unwrap();
        assert_eq!(
            crate::marathon::format_utc(window.event_start),
            "2026-12-25T18:00:00Z"
        );
        assert!(announcement_window(&settings, utc("2026-12-25T18:00:00Z")).is_none());
    }

    #[test]
    fn next_week_gets_a_new_run_key_after_event() {
        let settings = settings(5, "18:00", 6, "17:00");
        let first = announcement_window(&settings, utc("2026-12-25T15:30:00Z")).unwrap();
        let next = announcement_window(&settings, utc("2027-01-01T15:30:00Z")).unwrap();
        assert_eq!(first.run_key, "2026-12-25");
        assert_eq!(next.run_key, "2027-01-01");
    }

    #[test]
    fn invalid_timezone_or_schedule_has_no_window() {
        let mut broken = settings(5, "18:00", 6, "17:00");
        broken.timezone = "Invalid/Zone".to_string();
        assert!(announcement_window(&broken, utc("2026-12-25T15:30:00Z")).is_none());

        let mut broken = settings(5, "25:99", 6, "17:00");
        broken.announce_time = "25:99".to_string();
        assert!(announcement_window(&broken, utc("2026-12-25T15:30:00Z")).is_none());
    }
}
