use rand::seq::IndexedRandom;
use serenity::all::{
    CommandInteraction, CommandOptionType, Context, CreateCommand, CreateCommandOption,
    CreateEmbed, CreateEmbedAuthor, CreateInteractionResponse, CreateInteractionResponseMessage,
    ResolvedValue,
};

// Хранит пары: (текст ответа и цвет полоски в HEX)
const ANSWERS: &[(&str, u32); 15] = &[
    ("Бесспорно 🟢", 0x77DD77),
    ("Предрешено 🟢", 0x77DD77),
    ("Никаких сомнений 🟢", 0x77DD77),
    ("Определённо да 🟢", 0x77DD77),
    ("Можешь быть уверен в этом 🟢", 0x77DD77),
    ("Пока не ясно, попробуй снова 🟡", 0xFDFD96),
    ("Спроси позже 🟡", 0xFDFD96),
    ("Лучше не рассказывать 🟡", 0xFDFD96),
    ("Сейчас нельзя предсказать 🟡", 0xFDFD96),
    ("Сконцентрируйся и спроси опять 🟡", 0xFDFD96),
    ("Даже не думай 🔴", 0xFF6961),
    ("Мой ответ — нет 🔴", 0xFF6961),
    ("По моим данным — нет 🔴", 0xFF6961),
    ("Перспективы не очень хорошие 🔴", 0xFF6961),
    ("Весьма сомнительно 🔴", 0xFF6961),
];

pub fn register() -> CreateCommand {
    CreateCommand::new("8ball")
        .description("Задать вопрос магическому шару предсказаний")
        .add_option(
            CreateCommandOption::new(CommandOptionType::String, "question", "ваш вопрос")
                .required(true),
        )
}

pub async fn run(ctx: &Context, interaction: &CommandInteraction) {
    let question = interaction
        .data
        .options()
        .first()
        .and_then(|opt| match opt.value {
            ResolvedValue::String(s) => Some(s),
            _ => None,
        })
        .unwrap_or("Без вопроса");

    let (answer, color) = {
        let mut rng = rand::rng();
        *ANSWERS
            .choose(&mut rng)
            .unwrap_or(&("Шар молчит...", 0x95A5A6))
    };

    let mut author = CreateEmbedAuthor::new(&interaction.user.name);
    if let Some(avatar_url) = interaction.user.avatar_url() {
        author = author.icon_url(avatar_url);
    }

    // Создаём карточку с полями (false - поля идут друг под другом)
    let embed = CreateEmbed::new()
        .author(author)
        .title("🎱 Магический шар")
        .field("Вопрос", question, false)
        .field("Ответ", answer, false)
        .color(color);

    let data = CreateInteractionResponseMessage::new().embed(embed);
    let builder = CreateInteractionResponse::Message(data);

    if let Err(err) = interaction.create_response(&ctx.http, builder).await {
        crate::log_error!("Error in /8ball command: {err:?}")
    }
}
