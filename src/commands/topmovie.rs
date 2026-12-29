use crate::db::{Db, DbKey, MovieWithVotes};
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

fn build_page(movies: &[MovieWithVotes], page: usize) -> (CreateEmbed, Vec<CreateActionRow>) {
    // Если голосов ещё нет, возвращаем заглушку без кнопок
    if movies.is_empty() {
        let embed = CreateEmbed::new()
            .title("🏆 Топ фильмов сервера")
            .description("Пока никто не оценил ни одного фильма.\nНайдите фильм через `/movie` и нажмите ❤️ или 👁️!")
            .color(0xFDFD96);
        return (embed, vec![]);
    }

    // Считаем общее количество страниц (деление с округлением вверх)
    let total_pages = movies.len().div_ceil(PAGE_SIZE);
    // Защита на случай, если страница вышла за пределы
    let current_page = page.min(total_pages - 1);

    // Формируем текст списка для текущей страницы
    let mut description = String::new();
    for (i, movie) in movies
        .iter()
        .enumerate()
        .skip(current_page * PAGE_SIZE)
        .take(PAGE_SIZE)
    {
        let medal = match i {
            0 => "🥇".to_string(),
            1 => "🥈".to_string(),
            2 => "🥉".to_string(),
            _ => format!("**{}.**", i + 1),
        };

        let year = movie.year.as_deref().unwrap_or("—");

        description.push_str(&format!(
            "{} **{}** ({}) — 👁️ **{}** | ❤️ **{}**\n",
            medal, movie.title, year, movie.watched, movie.likes
        ));
    }

    let embed = CreateEmbed::new()
        .title("🏆 Топ фильмов сервера")
        .description(description)
        .footer(CreateEmbedFooter::new(format!(
            "Страница {} из {} • Всего фильмов: {}",
            current_page + 1,
            total_pages,
            movies.len()
        )))
        .color(0xF1C40F);

    // Кнопка "Назад" (используем saturating_sub, чтобы 0 - 1 не вызвало панику у usize)
    let prev_btn = CreateButton::new(format!("topmovie_page_{}", current_page.saturating_sub(1)))
        .label("⬅️ Назад")
        .style(ButtonStyle::Secondary)
        .disabled(current_page == 0);

    // Кнопка "Вперёд"
    let next_btn = CreateButton::new(format!("topmovie_page_{}", current_page + 1))
        .label("Вперёд ➡️")
        .style(ButtonStyle::Secondary)
        .disabled(current_page + 1 >= total_pages);

    // Если страница всего одна, кнопки навигации можно вообще не показывать
    let components = if total_pages > 1 {
        vec![CreateActionRow::Buttons(vec![prev_btn, next_btn])]
    } else {
        vec![]
    };

    (embed, components)
}

pub fn register() -> CreateCommand {
    CreateCommand::new("topmovie").description("Рейтинг фильмов сервера по лайкам и просмотрам")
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

    let movies = match db.top_movies(guild_id.get()) {
        Ok(movies) => movies,
        Err(err) => {
            crate::log_error!("Failed to load top movies: {err:?}");
            let data = CreateInteractionResponseMessage::new()
                .content("Не удалось загрузить рейтинг фильмов.");
            let _ = interaction
                .create_response(&ctx.http, CreateInteractionResponse::Message(data))
                .await;
            return;
        }
    };

    let (embed, components) = build_page(&movies, 0);

    let data = CreateInteractionResponseMessage::new()
        .embed(embed)
        .components(components);

    if let Err(err) = interaction
        .create_response(&ctx.http, CreateInteractionResponse::Message(data))
        .await
    {
        crate::log_error!("Failed to send /topmovie: {err:?}");
    }
}

pub async fn handle_button(ctx: &Context, component: &ComponentInteraction) {
    // Вытаскиваем номер страницы из custom_id вида "topmovie_page_1"
    let Some(page_str) = component.data.custom_id.strip_prefix("topmovie_page_") else {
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

    let movies = match db.top_movies(guild_id.get()) {
        Ok(movies) => movies,
        Err(err) => {
            crate::log_error!("Failed to load top movies: {err:?}");
            return;
        }
    };

    let (embed, components) = build_page(&movies, page);

    let update = CreateInteractionResponse::UpdateMessage(
        CreateInteractionResponseMessage::new()
            .embed(embed)
            .components(components),
    );

    if let Err(err) = component.create_response(&ctx.http, update).await {
        crate::log_error!("Failed to switch /topmovie page: {err:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_movies(count: usize) -> Vec<MovieWithVotes> {
        (0..count)
            .map(|i| MovieWithVotes {
                film_id: i as u64 + 1,
                title: format!("Фильм {}", i + 1),
                year: Some("2020".to_string()),
                watched: 0,
                likes: 0,
            })
            .collect()
    }

    #[test]
    fn empty_top_has_no_buttons() {
        let (_, components) = build_page(&[], 0);
        assert!(components.is_empty());
    }

    #[test]
    fn single_page_has_no_navigation_buttons() {
        let movies = sample_movies(PAGE_SIZE);
        let (_, components) = build_page(&movies, 0);
        assert!(components.is_empty());
    }

    #[test]
    fn multiple_pages_have_navigation_and_clamp_page() {
        let movies = sample_movies(PAGE_SIZE + 1);
        let (_, components) = build_page(&movies, 0);
        assert_eq!(components.len(), 1);

        // Страница за пределами должна безопасно ограничиваться последней.
        let (_, clamped) = build_page(&movies, 99);
        assert_eq!(clamped.len(), 1);
    }
}
