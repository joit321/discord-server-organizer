use crate::db::{Db, DbKey, GuildSettings, Marathon};
use crate::marathon::{
    DesiredSchedule, EMOJI_CANCEL, EMOJI_EARLIER, EMOJI_LATER, EMOJI_SATURDAY, EMOJI_SUNDAY,
    ReactionCounts, compute_desired_schedule, format_local_datetime, format_utc, normalize_emoji,
    parse_utc,
};
use chrono::{DateTime, Duration, Utc};
use serenity::all::{
    ChannelId, Context, CreateAllowedMentions, CreateMessage, EditMessage, EditScheduledEvent,
    GuildId, MessageId, Reaction, ScheduledEventId,
};
use std::sync::Arc;

async fn get_db(ctx: &Context) -> Option<Arc<Db>> {
    let data = ctx.data.read().await;
    data.get::<DbKey>().cloned()
}

fn is_bot_member(reaction: &Reaction) -> bool {
    reaction
        .member
        .as_ref()
        .map(|member| member.user.bot)
        .unwrap_or(false)
}

async fn is_bot_reaction(
    ctx: &Context,
    reaction: &Reaction,
    guild_id: GuildId,
    user_id: u64,
) -> bool {
    if is_bot_member(reaction) {
        return true;
    }
    // Реакция самого бота под собственным анонсом.
    if reaction.message_author_id == reaction.user_id {
        return true;
    }
    if ctx.cache.current_user().id == user_id {
        return true;
    }
    if let Some(guild) = ctx.cache.guild(guild_id) {
        if let Some(member) = guild.members.get(&serenity::all::UserId::new(user_id)) {
            return member.user.bot;
        }
    }
    match ctx.http.get_user(serenity::all::UserId::new(user_id)).await {
        Ok(user) => user.bot,
        Err(_) => false,
    }
}

pub async fn on_reaction_add(ctx: &Context, reaction: &Reaction) {
    handle_reaction(ctx, reaction, true).await;
}

pub async fn on_reaction_remove(ctx: &Context, reaction: &Reaction) {
    handle_reaction(ctx, reaction, false).await;
}

async fn handle_reaction(ctx: &Context, reaction: &Reaction, added: bool) {
    let Some(guild_id) = reaction.guild_id else {
        return;
    };
    let Some(user_id) = reaction.user_id else {
        return;
    };
    if is_bot_reaction(ctx, reaction, guild_id, user_id.get()).await {
        return;
    }

    let Some(emoji) = normalize_emoji(&reaction.emoji.to_string()) else {
        return;
    };
    let Some(db) = get_db(ctx).await else {
        return;
    };

    let Some(marathon) = db
        .get_marathon_by_message(reaction.message_id.get())
        .ok()
        .flatten()
    else {
        return;
    };
    if marathon.guild_id != guild_id.get() {
        return;
    }
    if marathon.announcement_channel_id != Some(reaction.channel_id.get()) {
        return;
    }

    let now_utc = Utc::now();
    // После старта события расписание не меняем.
    if !reactions_open(&marathon, now_utc) {
        return;
    }

    let changed = if added {
        db.add_marathon_reaction(marathon.id, user_id.get(), emoji)
            .unwrap_or(false)
    } else {
        db.remove_marathon_reaction(marathon.id, user_id.get(), emoji)
            .unwrap_or(false)
    };
    if !changed {
        return;
    }

    let settings = match db.get_or_create_settings(guild_id.get()) {
        Ok(settings) => settings,
        Err(err) => {
            eprintln!("Реакции: ошибка загрузки настроек: {err:?}");
            return;
        }
    };

    apply_schedule(ctx, &db, &marathon, &settings, now_utc).await;
}

pub(crate) fn reactions_open(marathon: &Marathon, now_utc: DateTime<Utc>) -> bool {
    parse_utc(&marathon.current_start_at)
        .map(|current_start| now_utc < current_start)
        .unwrap_or(false)
}

pub(crate) fn load_reaction_counts(db: &Db, marathon_id: i64, threshold: u32) -> ReactionCounts {
    let count = |emoji: &str| db.count_marathon_reactions(marathon_id, emoji).unwrap_or(0);
    let reached_at = |emoji: &str, count: u32| {
        if count >= threshold {
            db.marathon_reaction_reached_at(marathon_id, emoji, threshold)
                .ok()
                .flatten()
        } else {
            None
        }
    };

    let cancel = count(EMOJI_CANCEL);
    let saturday = count(EMOJI_SATURDAY);
    let sunday = count(EMOJI_SUNDAY);
    let earlier = count(EMOJI_EARLIER);
    let later = count(EMOJI_LATER);

    ReactionCounts {
        cancel,
        saturday,
        saturday_reached_at: reached_at(EMOJI_SATURDAY, saturday),
        sunday,
        sunday_reached_at: reached_at(EMOJI_SUNDAY, sunday),
        earlier,
        earlier_reached_at: reached_at(EMOJI_EARLIER, earlier),
        later,
        later_reached_at: reached_at(EMOJI_LATER, later),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ApplyOutcome {
    Unchanged,
    Cancelled,
    Updated {
        new_start: DateTime<Utc>,
        status: &'static str,
    },
}

/// Применяет накопленные реакции к состоянию киномарафона в БД.
/// Discord-сообщения и события обновляет вызывающий код.
pub(crate) fn apply_local_schedule(
    db: &Db,
    marathon: &Marathon,
    settings: &GuildSettings,
    now_utc: DateTime<Utc>,
) -> Result<ApplyOutcome, String> {
    let Some(current_start) = parse_utc(&marathon.current_start_at) else {
        return Err(format!(
            "некорректное текущее время киномарафона {}",
            marathon.id
        ));
    };
    if now_utc >= current_start {
        return Ok(ApplyOutcome::Unchanged);
    }
    let Some(base_start) = parse_utc(&marathon.base_start_at) else {
        return Err(format!(
            "некорректное базовое время киномарафона {}",
            marathon.id
        ));
    };

    let threshold = settings.reaction_threshold.max(1);
    let counts = load_reaction_counts(db, marathon.id, threshold);
    match compute_desired_schedule(settings, base_start, &counts) {
        DesiredSchedule::Cancel => {
            db.cancel_marathon(marathon.id)
                .map_err(|err| format!("ошибка отмены киномарафона: {err:?}"))?;
            Ok(ApplyOutcome::Cancelled)
        }
        DesiredSchedule::Start(new_start) => {
            let status = if new_start == base_start {
                "scheduled"
            } else {
                "rescheduled"
            };
            let new_start_str = format_utc(new_start);
            if marathon.current_start_at == new_start_str && marathon.status == status {
                return Ok(ApplyOutcome::Unchanged);
            }
            db.update_marathon_start(marathon.id, &new_start_str, status)
                .map_err(|err| format!("ошибка сохранения времени киномарафона: {err:?}"))?;
            Ok(ApplyOutcome::Updated { new_start, status })
        }
    }
}

async fn apply_schedule(
    ctx: &Context,
    db: &Db,
    marathon: &Marathon,
    settings: &GuildSettings,
    now_utc: DateTime<Utc>,
) {
    let outcome = match apply_local_schedule(db, marathon, settings, now_utc) {
        Ok(outcome) => outcome,
        Err(err) => {
            eprintln!("Реакции: {err}");
            return;
        }
    };

    match outcome {
        ApplyOutcome::Unchanged => {}
        ApplyOutcome::Cancelled => {
            if let Some(event_id) = marathon.scheduled_event_id {
                if let Err(err) = GuildId::new(marathon.guild_id)
                    .delete_scheduled_event(&ctx.http, ScheduledEventId::new(event_id))
                    .await
                {
                    eprintln!("Реакции: не удалось удалить событие Discord: {err:?}");
                }
            }
            let text = if marathon.is_test {
                "🧪 ❌ Тестовый киномарафон отменён. Тестовое событие удалено, данные сервера не изменены."
            } else {
                "❌ Киномарафон отменён по голосам участников. Фильм остаётся в активной предложке и может быть выбран снова в следующую пятницу."
            };
            publish_service_message(ctx, db, marathon, text, true).await;
        }
        ApplyOutcome::Updated { new_start, status } => {
            if let Some(event_id) = marathon.scheduled_event_id {
                let end = new_start + Duration::minutes(marathon.duration_minutes as i64);
                let builder = EditScheduledEvent::new()
                    .start_time(new_start)
                    .end_time(end);
                if let Err(err) = GuildId::new(marathon.guild_id)
                    .edit_scheduled_event(&ctx.http, ScheduledEventId::new(event_id), builder)
                    .await
                {
                    eprintln!("Реакции: не удалось обновить событие Discord: {err:?}");
                }
            }

            let local_time = format_local_datetime(settings, new_start);
            let voice = settings
                .movie_voice_channel_id
                .map(|id| format!(" Голосовой канал: <#{id}>."))
                .unwrap_or_default();
            let label = if marathon.is_test {
                "🧪 Тестовый киномарафон"
            } else {
                "Киномарафон"
            };
            let text = if status == "rescheduled" {
                format!("🗓 {label} перенесён на {local_time}.{voice}")
            } else {
                format!("🗓 {label} остаётся в базовое время: {local_time}.{voice}")
            };
            publish_service_message(ctx, db, marathon, &text, true).await;
        }
    }
}

async fn publish_service_message(
    ctx: &Context,
    db: &Db,
    marathon: &Marathon,
    text: &str,
    edit_existing: bool,
) {
    let Some(channel_id) = marathon.announcement_channel_id else {
        return;
    };
    let channel_id = ChannelId::new(channel_id);
    let message = CreateMessage::new()
        .content(text)
        .allowed_mentions(CreateAllowedMentions::new());

    if edit_existing {
        if let Some(service_id) = marathon.service_message_id {
            let edit = EditMessage::new().content(text);
            match channel_id
                .edit_message(&ctx.http, MessageId::new(service_id), edit)
                .await
            {
                Ok(_) => return,
                Err(err) => {
                    eprintln!("Реакции: не удалось обновить служебное сообщение: {err:?}");
                }
            }
        }
    }

    match channel_id.send_message(&ctx.http, message).await {
        Ok(sent) => {
            if let Err(err) = db.update_marathon_service_message(marathon.id, Some(sent.id.get())) {
                eprintln!("Реакции: не удалось сохранить ID служебного сообщения: {err:?}");
            }
        }
        Err(err) => {
            eprintln!("Реакции: не удалось отправить служебное сообщение: {err:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_filter_accepts_only_control_emojis() {
        assert_eq!(normalize_emoji("❌"), Some(EMOJI_CANCEL));
        assert_eq!(normalize_emoji("1️⃣"), Some(EMOJI_SATURDAY));
        assert_eq!(normalize_emoji("2️⃣"), Some(EMOJI_SUNDAY));
        assert_eq!(normalize_emoji("⬅️"), Some(EMOJI_EARLIER));
        assert_eq!(normalize_emoji("➡️"), Some(EMOJI_LATER));
        assert_eq!(normalize_emoji("🔥"), None);
    }
}
