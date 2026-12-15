use crate::commands::movie::{MOVIE_DB, MovieInfo};
use serenity::all::{
    ButtonStyle, CommandInteraction, ComponentInteraction, Context, CreateActionRow, CreateButton,
    CreateCommand, CreateEmbed, CreateEmbedFooter, CreateInteractionResponse,
    CreateInteractionResponseMessage,
};

const PAGE_SIZE: usize = 5;

// Достаём фильмы из общей базы и сортируем по лайкам (а при равенстве — по просмотрам)
fn get_sorted_movies() -> Vec<MovieInfo> {
    let db = MOVIE_DB.lock().unwrap();
    let mut list: Vec<MovieInfo> = db
        .values()
        .filter(|m| !m.likes.is_empty() || !m.watched.is_empty())
        .cloned()
        .collect();

    list.sort_by(|a, b| {
        b.likes
            .len()
            .cmp(&a.likes.len())
            .then_with(|| b.watched.len().cmp(&a.watched.len()))
    });

    list
}

fn build_page(page: usize) -> (CreateEmbed, Vec<CreateActionRow>) {
    let movies = get_sorted_movies();

    // Если оценок ещё нет, возвращаем заглушку без кнопок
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

        description.push_str(&format!(
            "{} **{}** ({}) — 👁️ **{}** | ❤️ **{}**\n",
            medal,
            movie.title,
            movie.year,
            movie.watched.len(),
            movie.likes.len()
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
    let (embed, components) = build_page(0);

    let data = CreateInteractionResponseMessage::new()
        .embed(embed)
        .components(components);

    if let Err(err) = interaction
        .create_response(&ctx.http, CreateInteractionResponse::Message(data))
        .await
    {
        eprintln!("Ошибка отправки /topmovie: {err:?}");
    }
}

pub async fn handle_button(ctx: &Context, component: &ComponentInteraction) {
    // Вытаскиваем номер страницы из custom_id вида "topmovie_page_1"
    let Some(page_str) = component.data.custom_id.strip_prefix("topmovie_page_") else {
        return;
    };
    let page: usize = page_str.parse().unwrap_or(0);

    let (embed, components) = build_page(page);

    let update = CreateInteractionResponse::UpdateMessage(
        CreateInteractionResponseMessage::new()
            .embed(embed)
            .components(components),
    );

    if let Err(err) = component.create_response(&ctx.http, update).await {
        eprintln!("Ошибка переключения страницы /topmovie: {err:?}");
    }
}
