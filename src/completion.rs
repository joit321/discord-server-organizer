use crate::db::{Db, GuildSettings, Marathon};
use crate::marathon::{format_local_datetime, format_utc, parse_utc};
use chrono::{DateTime, Duration, Utc};
use serenity::all::{
    ChannelId, CreateAllowedMentions, CreateEmbed, CreateEmbedFooter, CreateMessage,
    EditScheduledEvent, GuildId, Http, ScheduledEventId, ScheduledEventStatus,
};

/// Момент окончания киномарафона: старт + длительность.
pub fn marathon_end_time(marathon: &Marathon) -> Option<DateTime<Utc>> {
    let start = parse_utc(&marathon.current_start_at)?;
    Some(start + Duration::minutes(marathon.duration_minutes as i64))
}

/// Если событие уже закончилось, возвращает время окончания.
pub fn completion_due(marathon: &Marathon, now_utc: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let end = marathon_end_time(marathon)?;
    (now_utc >= end).then_some(end)
}

/// Завершает активный киномарафон, переносит фильм в архив и уведомляет канал анонсов.
/// Возвращает `true`, если марафон был переведён в статус `completed`.
pub async fn finish_marathon(
    http: &Http,
    db: &Db,
    marathon: &Marathon,
    settings: &GuildSettings,
    completed_at: DateTime<Utc>,
    manual: bool,
) -> bool {
    if marathon.is_test {
        return false;
    }
    let movie = db.get_movie(marathon.film_id).ok().flatten();
    let (watched_count, likes_count) = db
        .vote_counts(marathon.guild_id, marathon.film_id)
        .unwrap_or((0, 0));

    let result = match db.complete_marathon_and_archive(
        marathon.id,
        marathon.guild_id,
        marathon.film_id,
        &format_utc(completed_at),
        manual,
    ) {
        Ok(result) => result,
        Err(err) => {
            crate::log_error!(
                "Marathon completion {}: database error: {err:?}",
                marathon.id
            );
            return false;
        }
    };
    if !result.transitioned {
        return false;
    }

    if manual {
        if let Some(event_id) = marathon.scheduled_event_id {
            let builder = EditScheduledEvent::new().status(ScheduledEventStatus::Completed);
            if let Err(err) = GuildId::new(marathon.guild_id)
                .edit_scheduled_event(http, ScheduledEventId::new(event_id), builder)
                .await
            {
                crate::log_error!(
                    "Marathon completion {}: failed to mark Discord event as completed: {err:?}",
                    marathon.id
                );
            }
        }
    }

    let channel_id = marathon
        .announcement_channel_id
        .or(settings.movie_announce_channel_id);
    if let Some(channel_id) = channel_id {
        let title = movie
            .as_ref()
            .map(|movie| movie.title.as_str())
            .unwrap_or("Фильм");
        let mut embed = CreateEmbed::new()
            .title("🎬 Киномарафон завершён")
            .description(format!(
                "Фильм «{title}» перенесён в кино-библиотеку сервера. Посмотреть архив можно командой `/library`."
            ))
            .field(
                "Дата просмотра",
                format_local_datetime(settings, completed_at),
                false,
            )
            .field(
                "Зафиксированные голоса",
                format!("❤️ {likes_count} • 👁️ {watched_count}"),
                true,
            )
            .color(0x2ECC71);
        if manual {
            embed = embed.footer(CreateEmbedFooter::new("Отмечен проведённым вручную"));
        }

        let message = CreateMessage::new()
            .embed(embed)
            .allowed_mentions(CreateAllowedMentions::new());
        if let Err(err) = ChannelId::new(channel_id).send_message(http, message).await {
            crate::log_error!(
                "Marathon completion {}: failed to send notification: {err:?}",
                marathon.id
            );
        }
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active_marathon(start: &str, duration: u32) -> Marathon {
        Marathon {
            id: 1,
            guild_id: 10,
            film_id: 20,
            announcement_channel_id: Some(30),
            announcement_message_id: Some(31),
            scheduled_event_id: Some(32),
            base_start_at: start.to_string(),
            current_start_at: start.to_string(),
            duration_minutes: duration,
            status: "scheduled".to_string(),
            service_message_id: None,
            is_test: false,
        }
    }

    #[test]
    fn completion_is_due_after_end_time() {
        let marathon = active_marathon("2026-12-26T14:00:00Z", 120);
        let before = parse_utc("2026-12-26T15:59:59Z").unwrap();
        let at_end = parse_utc("2026-12-26T16:00:00Z").unwrap();
        let after = parse_utc("2026-12-27T10:00:00Z").unwrap();

        assert!(completion_due(&marathon, before).is_none());
        assert_eq!(completion_due(&marathon, at_end), Some(at_end));
        assert_eq!(completion_due(&marathon, after), Some(at_end));
    }

    #[test]
    fn invalid_start_time_never_completes() {
        let marathon = active_marathon("не дата", 120);
        assert!(marathon_end_time(&marathon).is_none());
        assert!(completion_due(&marathon, Utc::now()).is_none());
    }
}
