mod commands;

use serenity::async_trait;
use serenity::builder::{CreateInteractionResponse, CreateInteractionResponseMessage};
use serenity::model::application::{Command, Interaction};
use serenity::model::gateway::Ready;
use serenity::model::id::GuildId;
use serenity::prelude::*;

struct Handler;

#[async_trait]
impl EventHandler for Handler {
    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        if let Interaction::Command(command) = interaction {
            println!("Received command interaction: {command:#?}");

            let content = match command.data.name.as_str() {
                "ping" => Some(commands::ping::run(&command.data.options())),
                _ => Some("not implemented :(".to_string()),
            };

            if let Some(content) = content {
                let data = CreateInteractionResponseMessage::new().content(content);
                let builder = CreateInteractionResponse::Message(data);
                if let Err(why) = command.create_response(&ctx.http, builder).await {
                    println!("Cannot respond to slash command: {why}");
                }
            }
        }
    }
    async fn ready(&self, ctx: Context, ready: Ready) {
        println!("{} is connected!", ready.user.name);

        if let Ok(guild_id_str) = std::env::var("GUILD_ID") {
            println!("***TEST***");
            let guild_id = GuildId::new(guild_id_str.parse().expect("GUILD_ID must be an integer"));

            let commands = guild_id
                .set_commands(&ctx.http, vec![commands::ping::register()])
                .await;

            match commands {
                Ok(cmds) => {
                    let names: Vec<_> = cmds.iter().map(|c| &c.name).collect();
                    println!("Зарегистрированы команды сервера: {:?}", names);
                }
                Err(e) => eprintln!("Ошибка регистрации команд: {}", e),
            }
        } else {
            let global_command =
                Command::create_global_command(&ctx.http, commands::ping::register())
                    .await
                    .expect("Failed register global command.");
            println!("Created the global slash command: {}", global_command.name);
        }
    }
}

#[tokio::main]
async fn main() {
    dotenvy::dotenv().ok();
    let token = std::env::var("DISCORD_TOKEN").expect("Expected token in the environment!");

    let mut client = Client::builder(&token, GatewayIntents::empty())
        .event_handler(Handler)
        .await
        .expect("Err creating client");

    if let Err(why) = client.start().await {
        println!("Error starting client: {why:?}");
    }
}
