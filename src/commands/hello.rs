use serenity::all::{
    CommandInteraction, Context, CreateCommand, CreateInteractionResponse,
    CreateInteractionResponseMessage,
};

pub fn register() -> CreateCommand {
    CreateCommand::new("hello").description("Поздороваться с ботом")
}

pub async fn run(ctx: &Context, interaction: &CommandInteraction) {
    let user_name = &interaction.user.name;
    let reply_text = format!("Привет, **{}**! Я работаю на Rust 🦀", user_name);

    let data = CreateInteractionResponseMessage::new().content(reply_text);
    let builder = CreateInteractionResponse::Message(data);

    if let Err(err) = interaction.create_response(&ctx.http, builder).await {
        crate::log_error!("Failed to respond to slash command: {err:?}");
    }
}
