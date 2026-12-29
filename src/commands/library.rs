use crate::db::{Db, DbKey, LibraryMovie};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use serenity::all::{
    ButtonStyle, CommandInteraction, ComponentInteraction, Context, CreateActionRow, CreateButton,
    CreateCommand, CreateEmbed, CreateEmbedFooter, CreateInteractionResponse,
    CreateInteractionResponseMessage,
};
use std::sync::Arc;

const PAGE_SIZE: usize = 5;

async fn get_db(ctx: &Context) -> Option<Arc<Db>> {
    let data = ctx.data.read().await;
    data.get::<DbKey>().cloned()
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

fn format_watched_date(watched_at: &str, timezone: &str) -> String {
    match DateTime::parse_from_rfc3339(watched_at) {
        Ok(dt) => {
            let utc = dt.with_timezone(&Utc);
            match timezone.parse::<Tz>() {
                Ok(tz) => utc.with_timezone(&tz).format("%d.%m.%Y").to_string(),
                Err(_) => utc.format("%d.%m.%Y").to_string(),
            }
        }
        Err(_) => watched_at.to_string(),
    }
}

fn build_page(
    movies: &[LibraryMovie],
    page: usize,
    timezone: &str,
) -> (CreateEmbed, Vec<CreateActionRow>) {
    if movies.is_empty() {
        let embed = CreateEmbed::new()
            .title("📚 Кино-библиотека сервера")
            .description(
                "Архив пока пуст. Завершённые киномарафоны будут появляться здесь автоматически.",
            )
            .color(0x9B59B6);
        return (embed, vec![]);
    }

    let total_pages = movies.len().div_ceil(PAGE_SIZE);
    let current_page = page.min(total_pages - 1);

    let mut description = String::new();
    for (offset, movie) in movies
        .iter()
        .skip(current_page * PAGE_SIZE)
        .take(PAGE_SIZE)
        .enumerate()
    {
        let number = current_page * PAGE_SIZE + offset + 1;
        let year = movie.year.as_deref().unwrap_or("—");
        let watched = format_watched_date(&movie.watched_at, timezone);
        description.push_str(&format!(
            "**{}.** **{}** ({}) — 📅 {} — 👁️ **{}** | ❤️ **{}**\n",
            number,
            truncate_chars(&movie.title, 100),
            year,
            watched,
            movie.watched_count,
            movie.likes_count
        ));
    }

    let embed = CreateEmbed::new()
        .title("📚 Кино-библиотека сервера")
        .description(description)
        .footer(CreateEmbedFooter::new(format!(
            "Страница {} из {} • Всего фильмов: {}",
            current_page + 1,
            total_pages,
            movies.len()
        )))
        .color(0x9B59B6);

    let prev_btn = CreateButton::new(format!("library_page_{}", current_page.saturating_sub(1)))
        .label("⬅️ Назад")
        .style(ButtonStyle::Secondary)
        .disabled(current_page == 0);
    let next_btn = CreateButton::new(format!("library_page_{}", current_page + 1))
        .label("Вперёд ➡️")
        .style(ButtonStyle::Secondary)
        .disabled(current_page + 1 >= total_pages);

    let components = if total_pages > 1 {
        vec![CreateActionRow::Buttons(vec![prev_btn, next_btn])]
    } else {
        vec![]
    };

    (embed, components)
}

pub fn register() -> CreateCommand {
    CreateCommand::new("library").description("Кино-библиотека сервера: просмотренные фильмы")
}

async fn load_timezone(db: &Db, guild_id: u64) -> String {
    match db.get_or_create_settings(guild_id) {
        Ok(settings) => settings.timezone,
        Err(err) => {
            crate::log_error!("Failed to load settings for /library: {err:?}");
            "Europe/Moscow".to_string()
        }
    }
}

pub async fn run(ctx: &Context, interaction: &CommandInteraction) {
    let Some(guild_id) = interaction.guild_id else {
        let data =
            CreateInteractionResponseMessage::new().content("Команда доступна только на сервере.");
        let _ = interaction
            .create_response(&ctx.http, CreateInteractionResponse::Message(data))
            .await;
        return;
    };

    let Some(db) = get_db(ctx).await else {
        let data = CreateInteractionResponseMessage::new().content("База данных недоступна.");
        let _ = interaction
            .create_response(&ctx.http, CreateInteractionResponse::Message(data))
            .await;
        return;
    };

    let movies = match db.library(guild_id.get()) {
        Ok(movies) => movies,
        Err(err) => {
            crate::log_error!("Failed to load movie library: {err:?}");
            let data = CreateInteractionResponseMessage::new()
                .content("Не удалось загрузить кино-библиотеку.");
            let _ = interaction
                .create_response(&ctx.http, CreateInteractionResponse::Message(data))
                .await;
            return;
        }
    };
    let timezone = load_timezone(&db, guild_id.get()).await;
    let (embed, components) = build_page(&movies, 0, &timezone);

    let data = CreateInteractionResponseMessage::new()
        .embed(embed)
        .components(components);
    if let Err(err) = interaction
        .create_response(&ctx.http, CreateInteractionResponse::Message(data))
        .await
    {
        crate::log_error!("Failed to send /library: {err:?}");
    }
}

pub async fn handle_button(ctx: &Context, component: &ComponentInteraction) {
    let Some(page_str) = component.data.custom_id.strip_prefix("library_page_") else {
        return;
    };
    let Ok(page) = page_str.parse::<usize>() else {
        return;
    };
    let Some(guild_id) = component.guild_id else {
        return;
    };
    let Some(db) = get_db(ctx).await else {
        return;
    };

    let movies = match db.library(guild_id.get()) {
        Ok(movies) => movies,
        Err(err) => {
            crate::log_error!("Failed to load movie library: {err:?}");
            return;
        }
    };
    let timezone = load_timezone(&db, guild_id.get()).await;
    let (embed, components) = build_page(&movies, page, &timezone);

    let update = CreateInteractionResponse::UpdateMessage(
        CreateInteractionResponseMessage::new()
            .embed(embed)
            .components(components),
    );
    if let Err(err) = component.create_response(&ctx.http, update).await {
        crate::log_error!("Failed to switch /library page: {err:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_movies(count: usize) -> Vec<LibraryMovie> {
        (0..count)
            .map(|i| LibraryMovie {
                film_id: i as u64 + 1,
                title: format!("Фильм {}", i + 1),
                year: Some("2020".to_string()),
                poster_url: None,
                watched_at: "2026-12-26T14:00:00Z".to_string(),
                likes_count: 2,
                watched_count: 3,
            })
            .collect()
    }

    #[test]
    fn empty_library_has_no_buttons() {
        let (_, components) = build_page(&[], 0, "Europe/Moscow");
        assert!(components.is_empty());
    }

    #[test]
    fn single_page_has_no_navigation_buttons() {
        let movies = sample_movies(PAGE_SIZE);
        let (_, components) = build_page(&movies, 0, "Europe/Moscow");
        assert!(components.is_empty());
    }

    #[test]
    fn multiple_pages_have_navigation_and_clamp_page() {
        let movies = sample_movies(PAGE_SIZE + 1);
        let (_, components) = build_page(&movies, 0, "Europe/Moscow");
        assert_eq!(components.len(), 1);
        let debug = format!("{:?}", components);
        assert!(debug.contains("library_page_0"));
        assert!(debug.contains("library_page_1"));

        let (_, clamped) = build_page(&movies, 99, "Europe/Moscow");
        assert_eq!(clamped.len(), 1);
    }

    #[test]
    fn watched_date_is_formatted_in_guild_timezone() {
        assert_eq!(
            format_watched_date("2026-12-26T23:30:00Z", "Europe/Moscow"),
            "27.12.2026"
        );
        assert_eq!(
            format_watched_date("2026-12-26T23:30:00Z", "UTC"),
            "26.12.2026"
        );
        assert_eq!(format_watched_date("bad-date", "Europe/Moscow"), "bad-date");
    }
}
