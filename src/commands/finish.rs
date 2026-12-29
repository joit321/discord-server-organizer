use crate::db::{Db, DbKey};
use crate::permissions::has_manage_permissions;
use chrono::Utc;
use serenity::all::{
    CommandInteraction, Context, CreateCommand, CreateInteractionResponse,
    CreateInteractionResponseMessage, Permissions,
};
use std::sync::Arc;

pub fn register() -> CreateCommand {
    CreateCommand::new("finish")
        .description("Отметить активный киномарафон проведённым вручную")
        .default_member_permissions(Permissions::MANAGE_GUILD)
        .dm_permission(false)
}

async fn get_db(ctx: &Context) -> Option<Arc<Db>> {
    let data = ctx.data.read().await;
    data.get::<DbKey>().cloned()
}

async fn respond_ephemeral(ctx: &Context, interaction: &CommandInteraction, text: &str) {
    let message = CreateInteractionResponseMessage::new()
        .content(text)
        .ephemeral(true);
    if let Err(err) = interaction
        .create_response(&ctx.http, CreateInteractionResponse::Message(message))
        .await
    {
        crate::log_error!("Failed to respond to /finish: {err:?}");
    }
}

pub async fn run(ctx: &Context, interaction: &CommandInteraction) {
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

    let marathon = match db.get_active_marathon(guild_id.get()) {
        Ok(Some(marathon)) => marathon,
        Ok(None) => {
            respond_ephemeral(ctx, interaction, "❌ Активный киномарафон не найден.").await;
            return;
        }
        Err(err) => {
            crate::log_error!("Failed to load active marathon: {err:?}");
            respond_ephemeral(ctx, interaction, "❌ Не удалось загрузить киномарафон.").await;
            return;
        }
    };

    let title = db
        .get_movie(marathon.film_id)
        .ok()
        .flatten()
        .map(|movie| movie.title)
        .unwrap_or_else(|| "Фильм".to_string());
    let settings = match db.get_or_create_settings(guild_id.get()) {
        Ok(settings) => settings,
        Err(err) => {
            crate::log_error!("Failed to load settings for /finish: {err:?}");
            respond_ephemeral(ctx, interaction, "❌ Не удалось загрузить настройки.").await;
            return;
        }
    };

    let completed =
        crate::completion::finish_marathon(&ctx.http, &db, &marathon, &settings, Utc::now(), true)
            .await;
    if completed {
        respond_ephemeral(
            ctx,
            interaction,
            &format!("✅ Киномарафон завершён. Фильм «{title}» перенесён в кино-библиотеку."),
        )
        .await;
    } else {
        respond_ephemeral(ctx, interaction, "❌ Не удалось завершить киномарафон.").await;
    }
}
