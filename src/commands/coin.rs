use rand::RngExt;
use serenity::all::{
    CommandInteraction, Context, CreateCommand, CreateEmbed, CreateEmbedAuthor,
    CreateInteractionResponse, CreateInteractionResponseMessage,
};

pub fn register() -> CreateCommand {
    CreateCommand::new("coin").description("Подбросить монетку")
}

pub async fn run(ctx: &Context, interaction: &CommandInteraction) {
    let is_heads: bool = rand::rng().random_bool(0.5);
    let result: &str = if is_heads {
        "🪙 Выпал **Орёл**"
    } else {
        "🪙 Выпала **Решка**"
    };

    let mut author: CreateEmbedAuthor = CreateEmbedAuthor::new(&interaction.user.name);
    if let Some(avatar_url) = interaction.user.avatar_url() {
        author = author.icon_url(avatar_url);
    }

    let embed: CreateEmbed = CreateEmbed::new()
        .author(author)
        .description(result)
        .color(0xF1C40F);

    let data = CreateInteractionResponseMessage::new().embed(embed);
    let builder: CreateInteractionResponse = CreateInteractionResponse::Message(data);

    if let Err(err) = interaction.create_response(&ctx.http, builder).await {
        crate::log_error!("Error in /coin command: {err:?}")
    }
}
