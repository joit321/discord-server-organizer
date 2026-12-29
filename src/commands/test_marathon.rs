use crate::db::{Db, DbKey, MovieMetadata, MovieWithVotes, NewMarathon};
use crate::marathon::{format_utc, next_event_start};
use crate::permissions::has_manage_permissions;
use chrono::{Duration, Utc};
use serenity::all::{
    ChannelId, CommandInteraction, CommandOptionType, Context, CreateAllowedMentions,
    CreateCommand, CreateCommandOption, CreateMessage, EditInteractionResponse, GuildId,
    Permissions, ScheduledEventId,
};
use std::sync::Arc;

async fn get_db(ctx: &Context) -> Option<Arc<Db>> {
    let data = ctx.data.read().await;
    data.get::<DbKey>().cloned()
}

pub fn register() -> CreateCommand {
    CreateCommand::new("testmarathon")
        .description("🧪 Тестовый анонс киномарафона с проверкой реакций (для админов)")
        .default_member_permissions(Permissions::MANAGE_GUILD)
        .dm_permission(false)
        .add_option(
            CreateCommandOption::new(
                CommandOptionType::Boolean,
                "cleanup",
                "Отменить активные тестовые марафоны и удалить их события Discord",
            )
            .required(false),
        )
}

fn cleanup_requested(interaction: &CommandInteraction) -> bool {
    interaction
        .data
        .options()
        .into_iter()
        .find(|option| option.name == "cleanup")
        .and_then(|option| match option.value {
            serenity::all::ResolvedValue::Boolean(value) => Some(value),
            _ => None,
        })
        .unwrap_or(false)
}

async fn respond_ephemeral(ctx: &Context, interaction: &CommandInteraction, text: &str) {
    let response = EditInteractionResponse::new().content(text);
    if let Err(err) = interaction.edit_response(&ctx.http, response).await {
        crate::log_error!("Failed to respond to /testmarathon: {err:?}");
    }
}

async fn cleanup_test_marathons(
    ctx: &Context,
    db: &Db,
    guild_id: GuildId,
) -> Result<usize, String> {
    let marathons = db
        .list_active_test_marathons(guild_id.get())
        .map_err(|err| format!("failed to load test marathons: {err:?}"))?;
    let mut cancelled = 0;
    for marathon in marathons {
        if let Some(event_id) = marathon.scheduled_event_id {
            if let Err(err) = guild_id
                .delete_scheduled_event(&ctx.http, ScheduledEventId::new(event_id))
                .await
            {
                crate::log_error!(
                    "Test marathon {}: failed to delete Discord event: {err:?}",
                    marathon.id
                );
            }
        }
        if let Err(err) = db.cancel_marathon(marathon.id) {
            crate::log_error!(
                "Test marathon {}: failed to cancel in database: {err:?}",
                marathon.id
            );
            continue;
        }
        cancelled += 1;
    }
    Ok(cancelled)
}

fn fallback_test_movie() -> (MovieMetadata, MovieWithVotes) {
    let movie = MovieMetadata {
        film_id: 0,
        title: "Тестовый фильм".to_string(),
        description: Some(
            "🧪 Это тестовый анонс для проверки карточки, реакций и события Discord. Фильм не будет добавлен в кино-библиотеку.".to_string(),
        ),
        ..Default::default()
    };
    let top = MovieWithVotes {
        film_id: movie.film_id,
        title: movie.title.clone(),
        year: movie.year.clone(),
        watched: 0,
        likes: 0,
    };
    (movie, top)
}

fn select_movie_for_test(
    db: &Db,
    guild_id: u64,
) -> Result<(MovieMetadata, MovieWithVotes), String> {
    let top = db
        .top_movies(guild_id)
        .map_err(|err| format!("failed to read top movies: {err:?}"))?;
    if let Some(top_movie) = top.into_iter().next() {
        match db.get_movie(top_movie.film_id) {
            Ok(Some(movie)) => return Ok((movie, top_movie)),
            Ok(None) => {}
            Err(err) => return Err(format!("failed to read movie: {err:?}")),
        }
    }

    let (movie, top) = fallback_test_movie();
    db.upsert_movie(&movie)
        .map_err(|err| format!("failed to save test movie: {err:?}"))?;
    Ok((movie, top))
}

pub async fn run(ctx: &Context, interaction: &CommandInteraction) {
    // Откладываем эфемерный ответ, чтобы не упереться в лимит Discord в 3 секунды:
    // команда делает несколько сетевых запросов (сообщение, реакции, событие).
    if let Err(err) = interaction.defer_ephemeral(&ctx.http).await {
        crate::log_error!("Failed to defer /testmarathon response: {err:?}");
        return;
    }

    let Some(guild_id) = interaction.guild_id else {
        respond_ephemeral(ctx, interaction, "Команда доступна только на сервере.").await;
        return;
    };

    if !has_manage_permissions(ctx, interaction) {
        respond_ephemeral(
            ctx,
            interaction,
            "❌ Недостаточно прав. Нужно право «Управление сервером» или «Администратор».",
        )
        .await;
        return;
    }

    let Some(db) = get_db(ctx).await else {
        respond_ephemeral(ctx, interaction, "❌ База данных недоступна.").await;
        return;
    };

    if cleanup_requested(interaction) {
        match cleanup_test_marathons(ctx, &db, guild_id).await {
            Ok(0) => {
                respond_ephemeral(ctx, interaction, "Активных тестовых марафонов не найдено.")
                    .await;
            }
            Ok(count) => {
                respond_ephemeral(
                    ctx,
                    interaction,
                    &format!(
                        "🧪 Отменено тестовых марафонов: {count}. Тестовые события Discord удалены."
                    ),
                )
                .await;
            }
            Err(err) => {
                crate::log_error!("Failed to clean up test marathons: {err}");
                respond_ephemeral(
                    ctx,
                    interaction,
                    "❌ Не удалось очистить тестовые марафоны. Подробности в логах бота.",
                )
                .await;
            }
        }
        return;
    }

    let settings = match db.get_or_create_settings(guild_id.get()) {
        Ok(settings) => settings,
        Err(err) => {
            crate::log_error!("Failed to load settings for /testmarathon: {err:?}");
            respond_ephemeral(ctx, interaction, "❌ Не удалось загрузить настройки.").await;
            return;
        }
    };

    let Some(channel_id) = settings.movie_announce_channel_id else {
        respond_ephemeral(
            ctx,
            interaction,
            "❌ Не настроен канал анонсов кино. Сначала выполните `/settings movie-channel`.",
        )
        .await;
        return;
    };
    let channel_id = ChannelId::new(channel_id);

    let now = Utc::now();
    let Some(event_start) = next_event_start(&settings, now, Duration::hours(2)) else {
        respond_ephemeral(
            ctx,
            interaction,
            "❌ Не удалось вычислить время тестового события. Проверьте таймзону и расписание в `/settings`.",
        )
        .await;
        return;
    };

    let (movie, top) = match select_movie_for_test(&db, guild_id.get()) {
        Ok(pair) => pair,
        Err(err) => {
            crate::log_error!("Failed to prepare test announcement: {err}");
            respond_ephemeral(
                ctx,
                interaction,
                "❌ Не удалось подготовить данные тестового анонса.",
            )
            .await;
            return;
        }
    };

    // При повторном запуске теста убираем прошлые активные тестовые события.
    let previous_cleaned = cleanup_test_marathons(ctx, &db, guild_id)
        .await
        .unwrap_or_else(|err| {
            crate::log_error!("Failed to clean up previous test marathons: {err}");
            0
        });

    let embed =
        crate::scheduler::build_announcement_embed(&movie, &top, &settings, event_start, true);
    let message = CreateMessage::new()
        .content("🧪 **Тестовый анонс киномарафона.** Поставьте реакции под сообщением, чтобы проверить отмену и перенос. Пинги отключены.")
        .embed(embed)
        .allowed_mentions(CreateAllowedMentions::new());

    let sent = match channel_id.send_message(&ctx.http, message).await {
        Ok(message) => message,
        Err(err) => {
            crate::log_error!("Failed to send test announcement: {err:?}");
            respond_ephemeral(
                ctx,
                interaction,
                "❌ Не удалось отправить тестовый анонс в канал.",
            )
            .await;
            return;
        }
    };

    crate::scheduler::add_reactions(&ctx.http, &sent).await;

    let (event_id, event_note) = match settings.movie_voice_channel_id {
        None => (
            None,
            "Событие Discord не создано: не настроен голосовой канал (`/settings movie-voice-channel`).".to_string(),
        ),
        Some(voice_channel_id) => match crate::scheduler::create_discord_event(
            &ctx.http,
            &settings,
            &movie,
            event_start,
            ChannelId::new(voice_channel_id),
            true,
        )
        .await
        {
            Ok(id) => (Some(id), format!("Создано тестовое событие Discord (ID {id}).")),
            Err(err) => {
                crate::log_error!("Failed to create test Discord event: {err:?}");
                (
                    None,
                    "Не удалось создать тестовое событие Discord. Подробности в логах бота."
                        .to_string(),
                )
            }
        },
    };

    let marathon = NewMarathon {
        guild_id: guild_id.get(),
        film_id: movie.film_id,
        announcement_channel_id: Some(channel_id.get()),
        announcement_message_id: Some(sent.id.get()),
        scheduled_event_id: event_id,
        base_start_at: format_utc(event_start),
        current_start_at: format_utc(event_start),
        duration_minutes: settings.event_duration_minutes,
    };

    if let Err(err) = db.create_test_marathon(&marathon) {
        crate::log_error!("Failed to save test marathon: {err:?}");
        if let Some(event_id) = event_id {
            if let Err(delete_err) = guild_id
                .delete_scheduled_event(&ctx.http, ScheduledEventId::new(event_id))
                .await
            {
                crate::log_error!(
                    "Failed to delete test event after database error: {delete_err:?}"
                );
            }
        }
        respond_ephemeral(
            ctx,
            interaction,
            "❌ Тестовый анонс отправлен, но не удалось сохранить его состояние в БД.",
        )
        .await;
        return;
    }

    let mut response = format!(
        "🧪 Тестовый анонс отправлен в <#{}>.\n{event_note}\nПорог реакций: {}. Поставьте ❌ / 1️⃣ / 2️⃣ / ⬅️ / ➡️ под анонсом — бот обработает их как обычно, но данные сервера и архив не изменятся.\nДля завершения теста используйте `/testmarathon cleanup:true`.",
        channel_id.get(),
        settings.reaction_threshold
    );
    if previous_cleaned > 0 {
        response.push_str(&format!(
            "\nПредыдущих активных тестовых марафонов отменено: {previous_cleaned}."
        ));
    }
    respond_ephemeral(ctx, interaction, &response).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_test_movie_has_safe_placeholder_data() {
        let (movie, top) = fallback_test_movie();
        assert_eq!(movie.film_id, 0);
        assert_eq!(top.film_id, 0);
        assert_eq!(movie.title, top.title);
        assert!(movie.title.contains("Тестовый"));
        assert!(
            movie
                .description
                .as_deref()
                .unwrap_or_default()
                .contains("не будет добавлен")
        );
    }
}
