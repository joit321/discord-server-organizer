use serde::Deserialize;
use serenity::all::{
    ButtonStyle, CommandInteraction, CommandOptionType, ComponentInteraction, Context,
    CreateActionRow, CreateButton, CreateCommand, CreateCommandOption, CreateEmbed,
    CreateInteractionResponse, CreateInteractionResponseMessage, EditInteractionResponse,
    ResolvedValue,
};
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

// Информация о фильме
#[derive(Clone, Default)]
pub struct MovieInfo {
    pub title: String,
    pub year: String,
    pub likes: HashSet<u64>,
    pub watched: HashSet<u64>,
}

pub static MOVIE_DB: LazyLock<Mutex<HashMap<u64, MovieInfo>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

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

// Генерация кнопок с актуальными счётчиками
fn build_buttons(film_id: u64) -> Vec<CreateActionRow> {
    // Количество лайков и просмотров на фильме
    let (watched_count, likes_count) = {
        let stats = MOVIE_DB.lock().unwrap();
        stats
            .get(&film_id)
            .map(|info| (info.watched.len(), info.likes.len()))
            .unwrap_or((0, 0))
    };

    //Кнопки просмотров и лайков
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
        eprintln!("Ошибка defer: {err:?}");
        return;
    }

    let query = interaction
        .data
        .options()
        .first()
        .and_then(|opt| match opt.value {
            ResolvedValue::String(s) => Some(s),
            _ => None,
        })
        .unwrap_or("");

    let api_key = std::env::var("KP_API_KEY").expect("Не найден KP_API_KEY в .env");
    let client = reqwest::Client::new();

    let res = client
        .get("https://kinopoiskapiunofficial.tech/api/v2.1/films/search-by-keyword")
        .header("X-API-KEY", api_key)
        .query(&[("keyword", query), ("page", "1")])
        .send()
        .await;

    let search_data: SearchResponse = match res {
        Ok(resp) => match resp.json().await {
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
        },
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

    // Сохранение в памяти название фильма и год (для списка)
    {
        let mut db = MOVIE_DB.lock().unwrap();
        let entry = db.entry(film.film_id).or_default();
        entry.title = title_ru.to_string();
        entry.year = year.to_string();
    }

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

    // Собираем жанры и страны через запятую
    let genres_text = if film.genres.is_empty() {
        "—".to_string()
    } else {
        film.genres
            .iter()
            .map(|g| g.genre.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };

    let countries_text = if film.countries.is_empty() {
        "—".to_string()
    } else {
        film.countries
            .iter()
            .map(|c| c.country.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };

    let length_text = film.film_length.as_deref().unwrap_or("—");

    // Описание (обрезаем до 300 символов для прототипа)
    let mut desc = film
        .description
        .clone()
        .unwrap_or_else(|| "Описание отсутствует.".to_string());
    if desc.chars().count() > 300 {
        desc = desc.chars().take(300).collect::<String>() + "...";
    }

    // Собираем карточку прототипа
    let mut embed = CreateEmbed::new()
        .title(header)
        .url(format!("https://kinopoisk.ru/film/{}", film.film_id))
        .description(desc)
        .field("Кинопоиск", rating_text, true)
        .field("Длительность", length_text, true)
        .field("Страна", countries_text, true)
        .field("Жанры", genres_text, false)
        .color(0xFFB347);

    // Подставляем постер (меняем http:// на https://, чтобы Discord точно отобразил картинку)
    if let Some(poster) = film
        .poster_url_preview
        .as_ref()
        .or(film.poster_url.as_ref())
    {
        let secure_url = poster.replace("http://", "https://");
        embed = embed.thumbnail(secure_url);
    }

    let response = EditInteractionResponse::new()
        .embed(embed)
        .components(build_buttons(film.film_id));

    if let Err(err) = interaction.edit_response(&ctx.http, response).await {
        eprintln!("Ошибка отправки карточки: {err:?}");
    }
}

// Обработчик нажатий на кнопки
pub async fn handle_button(ctx: &Context, component: &ComponentInteraction) {
    let custom_id = component.data.custom_id.as_str();
    let user_id = component.user.id.get();

    let film_id: u64 = if let Some(id_str) = custom_id.strip_prefix("movie_like_") {
        let id = id_str.parse().unwrap_or(0);
        let mut stats = MOVIE_DB.lock().unwrap();
        let entry = stats.entry(id).or_default();
        if !entry.likes.remove(&user_id) {
            entry.likes.insert(user_id);
        }
        id
    } else if let Some(id_str) = custom_id.strip_prefix("movie_watched_") {
        let id = id_str.parse().unwrap_or(0);
        let mut stats = MOVIE_DB.lock().unwrap();
        let entry = stats.entry(id).or_default();
        if !entry.watched.remove(&user_id) {
            entry.watched.insert(user_id);
        }
        id
    } else {
        return;
    };

    let update = CreateInteractionResponse::UpdateMessage(
        CreateInteractionResponseMessage::new().components(build_buttons(film_id)),
    );

    if let Err(err) = component.create_response(&ctx.http, update).await {
        eprintln!("Ошибка обновления кнопок: {err:?}");
    }
}
