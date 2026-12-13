mod commands;

use serenity::all::Message;
use serenity::async_trait;
use serenity::model::application::{Command, Interaction};
use serenity::model::gateway::Ready;
// use serenity::model::id::GuildId;
use serenity::prelude::*;

struct Handler;

#[async_trait]
impl EventHandler for Handler {
    async fn message(&self, ctx: Context, msg: Message) {
        // игнорируем сообщения от самого бота
        if msg.author.bot {
            return;
        }

        if msg.content == "!ping" {
            let _ = msg.reply(&ctx.http, "Pong").await;
        }
    }
    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        // Пока сравнение по названию, в будущем сделать 2 match для Interaction::Component
        if let Interaction::Command(command) = interaction {
            match command.data.name.as_str() {
                "coin" => commands::coin::run(&ctx, &command).await,
                "hello" => commands::hello::run(&ctx, &command).await,
                "8ball" => commands::eight_ball::run(&ctx, &command).await,
                _ => println!("Неизвестная команда: {}", command.data.name),
            };
        }
    }
    async fn ready(&self, ctx: Context, ready: Ready) {
        println!("Бот {} успешно подключился к Discord!", ready.user.name);

        // Список всех slash-команд
        let commands_list = vec![
            commands::hello::register(),
            commands::coin::register(),
            commands::eight_ball::register(),
        ];

        // Регистрация комманд
        // Сделать Guild_ID для локальных тестов
        if let Err(err) = Command::set_global_commands(&ctx.http, commands_list).await {
            eprintln!("Ошибка в регистрации команды: {err:?}");
        } else {
            println!("Команды зарегестрированы!");
        }
    }
}

#[tokio::main]
async fn main() {
    dotenvy::dotenv().ok();
    let token = std::env::var("DISCORD_TOKEN").expect("Expected token in the environment!");

    let intents =
        GatewayIntents::GUILD_MESSAGES | GatewayIntents::MESSAGE_CONTENT | GatewayIntents::GUILDS;
    let mut client = Client::builder(&token, intents)
        .event_handler(Handler)
        .await
        .expect("Err creating client");

    if let Err(why) = client.start().await {
        println!("Error starting client: {why:?}");
    }
}
