use crate::db::{Db, DbKey, MovieMetadata, VoteType};
use serde::Deserialize;
use serenity::all::{
    ButtonStyle, CommandInteraction, CommandOptionType, ComponentInteraction, Context,
    CreateActionRow, CreateButton, CreateCommand, CreateCommandOption, CreateEmbed,
    CreateInteractionResponse, CreateInteractionResponseMessage, EditInteractionResponse,
    ResolvedValue,
};
use std::sync::Arc;

// Структуры JSON файла
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchResponse {
    films: Vec<FilmItem>,
}

// структура фильма
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FilmItem {
    film_id: u64,
    name_ru: Option<String>,
    name_en: Option<String>,
    year: Option<String>,
    description: Option<String>,
    film_length: Option<String>,
    #[serde(default)]
    countries: Vec<CountryItem>,
    #[serde(default)]
    genres: Vec<GenreItem>,
    rating: Option<String>,
    rating_vote_count: Option<u64>,
    poster_url: Option<String>,
    poster_url_preview: Option<String>,
}

#[derive(Deserialize)]
struct CountryItem {
    country: String,
}

#[derive(Deserialize)]
struct GenreItem {
    genre: String,
}

pub fn register() -> CreateCommand {
    CreateCommand::new("movie")
        .description("Найти фильм в интернете")
        .add_option(
            CreateCommandOption::new(CommandOptionType::String, "name", "Название фильма")
                .required(true),
        )
}

async fn get_db(ctx: &Context) -> Option<Arc<Db>> {
    let data = ctx.data.read().await;
    data.get::<DbKey>().cloned()
}

// Генерация кнопок с актуальными счётчиками
fn build_buttons(film_id: u64, watched_count: u32, likes_count: u32) -> Vec<CreateActionRow> {
    let watched_btn = CreateButton::new(format!("movie_watched_{}", film_id))
        .label(format!("Хочу посмотреть ({})", watched_count))
        .emoji('👁')
        .style(ButtonStyle::Secondary);

    let like_btn = CreateButton::new(format!("movie_like_{}", film_id))
        .label(format!("Нравится ({})", likes_count))
        .emoji('❤')
        .style(ButtonStyle::Secondary);

    vec![CreateActionRow::Buttons(vec![watched_btn, like_btn])]
}

pub async fn run(ctx: &Context, interaction: &CommandInteraction) {
    // Отложенный ответ, чтобы не упереться в лимит Discord в 3 секунды
    if let Err(err) = interaction.defer(&ctx.http).await {
        crate::log_error!("Failed to defer response: {err:?}");
        return;
    }

    let Some(guild_id) = interaction.guild_id else {
        let _ = interaction
            .edit_response(
                &ctx.http,
                EditInteractionResponse::new().content("Команда доступна только на сервере."),
            )
            .await;
        return;
    };

    let query = interaction
        .data
        .options()
        .first()
        .and_then(|opt| match opt.value {
            ResolvedValue::String(s) => Some(s),
            _ => None,
        })
        .unwrap_or("");

    let api_key = match std::env::var("KP_API_KEY") {
        Ok(value) if !value.trim().is_empty() => value,
        _ => {
            let _ = interaction
                .edit_response(
                    &ctx.http,
                    EditInteractionResponse::new()
                        .content("Ключ Кинопоиска не настроен: добавьте `KP_API_KEY` в `.env`."),
                )
                .await;
            return;
        }
    };

    let client = reqwest::Client::new();

    let response = match client
        .get("https://kinopoiskapiunofficial.tech/api/v2.1/films/search-by-keyword")
        .header("X-API-KEY", api_key)
        .query(&[("keyword", query), ("page", "1")])
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(err) => {
            let _ = interaction
                .edit_response(
                    &ctx.http,
                    EditInteractionResponse::new()
                        .content(format!("Ошибка запроса к Кинопоиску: {err}")),
                )
                .await;
            return;
        }
    };

    if !response.status().is_success() {
        let status = response.status();
        let _ = interaction
            .edit_response(
                &ctx.http,
                EditInteractionResponse::new()
                    .content(format!("Кинопоиск вернул ошибку: {status}")),
            )
            .await;
        return;
    }

    let search_data: SearchResponse = match response.json().await {
        Ok(data) => data,
        Err(err) => {
            let _ = interaction
                .edit_response(
                    &ctx.http,
                    EditInteractionResponse::new()
                        .content(format!("Ошибка разбора JSON от API: {err}")),
                )
                .await;
            return;
        }
    };

    // Берём первый фильм из массива "films"
    let Some(film) = search_data.films.first() else {
        let _ = interaction
            .edit_response(
                &ctx.http,
                EditInteractionResponse::new().content(format!("Фильм «{}» не найден 😔", query)),
            )
            .await;
        return;
    };

    // Собираем заголовок: Русское название (Оригинальное, Год)
    let title_ru = film.name_ru.as_deref().unwrap_or("Без названия");
    let year = film.year.as_deref().unwrap_or("—");

    let countries_text = if film.countries.is_empty() {
        "—".to_string()
    } else {
        film.countries
            .iter()
            .map(|c| c.country.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };

    let genres_text = if film.genres.is_empty() {
        "—".to_string()
    } else {
        film.genres
            .iter()
            .map(|g| g.genre.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };

    let poster_url = film
        .poster_url_preview
        .as_ref()
        .or(film.poster_url.as_ref())
        .map(|url| url.replace("http://", "https://"));

    let metadata = MovieMetadata {
        film_id: film.film_id,
        title: title_ru.to_string(),
        original_title: film.name_en.clone().filter(|name| !name.trim().is_empty()),
        year: Some(year.to_string()),
        description: film.description.clone(),
        rating: film.rating.clone(),
        rating_vote_count: film.rating_vote_count,
        duration: film.film_length.clone(),
        countries: (countries_text != "—").then_some(countries_text.clone()),
        genres: (genres_text != "—").then_some(genres_text.clone()),
        poster_url: poster_url.clone(),
    };

    let Some(db) = get_db(ctx).await else {
        let _ = interaction
            .edit_response(
                &ctx.http,
                EditInteractionResponse::new().content("База данных недоступна."),
            )
            .await;
        return;
    };

    let save_result = db
        .upsert_movie(&metadata)
        .and_then(|_| db.add_guild_movie(guild_id.get(), film.film_id));
    if let Err(err) = save_result {
        crate::log_error!("Failed to save movie to database: {err:?}");
        let _ = interaction
            .edit_response(
                &ctx.http,
                EditInteractionResponse::new().content("Не удалось сохранить фильм в базе."),
            )
            .await;
        return;
    }

    let (watched_count, likes_count) = db
        .vote_counts(guild_id.get(), film.film_id)
        .unwrap_or((0, 0));

    let header = match &film.name_en {
        Some(en) if !en.is_empty() => format!("{} / {} ({})", title_ru, en, year),
        _ => format!("{} ({})", title_ru, year),
    };

    // Обрабатываем рейтинг (учитываем, что API может вернуть "null" строкой или проценты ожидания)
    let rating_text = match film.rating.as_deref() {
        Some(r) if r != "null" && !r.is_empty() => {
            if let Some(votes) = film.rating_vote_count {
                format!("⭐ {} ({} оценок)", r, votes)
            } else {
                format!("⭐ {}", r)
            }
        }
        _ => "Нет оценки".to_string(),
    };

    let length_text = film.film_length.as_deref().unwrap_or("—");

    // Описание (обрезаем до 300 символов для отображения)
    let mut desc = film
        .description
        .clone()
        .unwrap_or_else(|| "Описание отсутствует.".to_string());
    if desc.chars().count() > 300 {
        desc = desc.chars().take(300).collect::<String>() + "...";
    }

    // Собираем карточку
    let mut embed = CreateEmbed::new()
        .title(header)
        .url(format!("https://kinopoisk.ru/film/{}", film.film_id))
        .description(desc)
        .field("Кинопоиск", rating_text, true)
        .field("Длительность", length_text, true)
        .field("Страна", countries_text, true)
        .field("Жанры", genres_text, false)
        .color(0xFFB347);

    if let Some(secure_url) = poster_url {
        embed = embed.thumbnail(secure_url);
    }

    let response = EditInteractionResponse::new()
        .embed(embed)
        .components(build_buttons(film.film_id, watched_count, likes_count));

    if let Err(err) = interaction.edit_response(&ctx.http, response).await {
        crate::log_error!("Failed to send movie card: {err:?}");
    }
}

async fn respond_ephemeral(ctx: &Context, component: &ComponentInteraction, text: &str) {
    let data = CreateInteractionResponseMessage::new()
        .content(text)
        .ephemeral(true);
    if let Err(err) = component
        .create_response(&ctx.http, CreateInteractionResponse::Message(data))
        .await
    {
        crate::log_error!("Failed to respond to button press: {err:?}");
    }
}

// Обработчик нажатий на кнопки
pub async fn handle_button(ctx: &Context, component: &ComponentInteraction) {
    let custom_id = component.data.custom_id.as_str();

    let (vote, film_id) = if let Some(id_str) = custom_id.strip_prefix("movie_like_") {
        (VoteType::Like, id_str.parse::<u64>())
    } else if let Some(id_str) = custom_id.strip_prefix("movie_watched_") {
        (VoteType::WantToWatch, id_str.parse::<u64>())
    } else {
        return;
    };

    let Ok(film_id) = film_id else {
        return;
    };

    let Some(guild_id) = component.guild_id else {
        return;
    };

    let Some(db) = get_db(ctx).await else {
        respond_ephemeral(ctx, component, "База данных недоступна.").await;
        return;
    };

    match db.toggle_vote(guild_id.get(), film_id, component.user.id.get(), vote) {
        Ok(Some(_)) => {
            let (watched_count, likes_count) =
                db.vote_counts(guild_id.get(), film_id).unwrap_or((0, 0));

            let update = CreateInteractionResponse::UpdateMessage(
                CreateInteractionResponseMessage::new().components(build_buttons(
                    film_id,
                    watched_count,
                    likes_count,
                )),
            );

            if let Err(err) = component.create_response(&ctx.http, update).await {
                crate::log_error!("Failed to update buttons: {err:?}");
            }
        }
        Ok(None) => {
            respond_ephemeral(
                ctx,
                component,
                "Фильм не найден в базе. Запустите `/movie` заново.",
            )
            .await;
        }
        Err(err) => {
            crate::log_error!("Failed to save vote to database: {err:?}");
            respond_ephemeral(ctx, component, "Не удалось сохранить голос.").await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_show_counts_and_film_id() {
        let rows = build_buttons(42, 3, 7);
        assert_eq!(rows.len(), 1);
        let debug = format!("{:?}", rows);
        assert!(debug.contains("movie_watched_42"));
        assert!(debug.contains("movie_like_42"));
        assert!(debug.contains("Хочу посмотреть (3)"));
        assert!(debug.contains("Нравится (7)"));
    }
}
