mod commands;
mod completion;
mod db;
mod marathon;
mod permissions;
mod reactions;
mod scheduler;
mod test_mode;
#[cfg(test)]
mod workflow_tests;

use serenity::all::{Message, Reaction};
use serenity::async_trait;
use serenity::model::application::{Command, Interaction};
use serenity::model::gateway::Ready;
use serenity::model::id::GuildId;
use serenity::prelude::*;
use std::sync::Arc;

struct Handler {
    test_guild_id: Option<GuildId>,
}

// Список всех slash-команд
fn registered_commands() -> Vec<serenity::all::CreateCommand> {
    vec![
        commands::coin::register(),
        commands::hello::register(),
        commands::movie::register(),
        commands::eight_ball::register(),
        commands::topmovie::register(),
        commands::settings::register(),
        commands::finish::register(),
        commands::library::register(),
        commands::test_marathon::register(),
        commands::update::register(),
    ]
}

#[async_trait]
impl EventHandler for Handler {
    async fn message(&self, ctx: Context, msg: Message) {
        // игнорируем сообщения от самого бота
        if msg.author.bot {
            return;
        }

        // Обрабатываем !ping от пользователя
        if msg.content == "!ping" {
            if let Err(err) = msg.reply(&ctx.http, "Pong").await {
                println!("Ошибка в ответе на !ping: {err:?}");
            } else {
                println!("Сообщение !ping было обработано");
            }
        }
    }
    // Сканирование голосовых каналов радаром
    async fn voice_state_update(
        &self,
        ctx: Context,
        old: Option<serenity::all::VoiceState>,
        new: serenity::all::VoiceState,
    ) {
        let Some(guild_id) = new.guild_id else {
            return;
        };
        if !test_mode::is_allowed(self.test_guild_id, guild_id) {
            return;
        }
        commands::voice_radar::on_voice_update(&ctx, &old, &new).await;
    }

    // Реакции под анонсом киномарафона
    async fn reaction_add(&self, ctx: Context, add_reaction: Reaction) {
        let Some(guild_id) = add_reaction.guild_id else {
            return;
        };
        if !test_mode::is_allowed(self.test_guild_id, guild_id) {
            return;
        }
        reactions::on_reaction_add(&ctx, &add_reaction).await;
    }

    async fn reaction_remove(&self, ctx: Context, removed_reaction: Reaction) {
        let Some(guild_id) = removed_reaction.guild_id else {
            return;
        };
        if !test_mode::is_allowed(self.test_guild_id, guild_id) {
            return;
        }
        reactions::on_reaction_remove(&ctx, &removed_reaction).await;
    }

    // Взаимодействия: команды и кнопки
    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        let interaction_guild = match &interaction {
            Interaction::Command(command) => command.guild_id,
            Interaction::Component(component) => component.guild_id,
            _ => None,
        };
        if let Some(guild_id) = interaction_guild {
            if !test_mode::is_allowed(self.test_guild_id, guild_id) {
                return;
            }
        }

        match interaction {
            Interaction::Command(command) => match command.data.name.as_str() {
                "coin" => commands::coin::run(&ctx, &command).await,
                "hello" => commands::hello::run(&ctx, &command).await,
                "movie" => commands::movie::run(&ctx, &command).await,
                "topmovie" => commands::topmovie::run(&ctx, &command).await,
                "8ball" => commands::eight_ball::run(&ctx, &command).await,
                "settings" => commands::settings::run(&ctx, &command).await,
                "finish" => commands::finish::run(&ctx, &command).await,
                "library" => commands::library::run(&ctx, &command).await,
                "testmarathon" => commands::test_marathon::run(&ctx, &command).await,
                "update" => commands::update::run(&ctx, &command).await,
                _ => println!("Неизвестная команда: {}", command.data.name),
            },
            Interaction::Component(component) => {
                if component.data.custom_id.starts_with("movie_") {
                    commands::movie::handle_button(&ctx, &component).await
                } else if component.data.custom_id.starts_with("topmovie_") {
                    commands::topmovie::handle_button(&ctx, &component).await
                } else if component.data.custom_id.starts_with("library_page_") {
                    commands::library::handle_button(&ctx, &component).await
                }
            }
            _ => {}
        }
    }
    // Запуск и регистрация комманд на сервере
    async fn ready(&self, ctx: Context, ready: Ready) {
        println!("Бот {} успешно подключился к Discord!", ready.user.name);

        let commands_list = registered_commands();

        if let Some(guild) = self.test_guild_id {
            println!("Запущен TEST режим! Регистрируем команды для сервера {guild}...");
            // Очищаем глобальные команды, чтобы тестовый режим не работал на других серверах.
            if let Err(err) = Command::set_global_commands(&ctx.http, vec![]).await {
                eprintln!("Ошибка очистки глобальных команд: {err:?}");
            }
            if let Err(err) = guild.set_commands(&ctx.http, commands_list).await {
                eprintln!("Ошибка регистрации команд для гильдии: {err:?}");
            } else {
                println!("Команды для тестового сервера зарегистрированы!");
            }
        } else {
            println!("GUILD_ID не указан. Запускаем глобальную регистрацию команд...");
            if let Err(err) = Command::set_global_commands(&ctx.http, commands_list).await {
                eprintln!("Ошибка в регистрации команды: {err:?}");
            } else {
                println!("Команды зарегистрированы!");
            }
        }
    }
}

#[tokio::main]
async fn main() {
    dotenvy::dotenv().ok();
    let token = std::env::var("DISCORD_TOKEN").expect("Токен DISCORD_TOKEN отсутствует в проекте!");

    let db_path = std::env::var("DATABASE_PATH").unwrap_or_else(|_| "data/bot.db".to_string());
    let db_path = std::path::PathBuf::from(db_path.trim());
    if let Some(parent) = db_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .unwrap_or_else(|err| panic!("Не удалось создать папку для БД: {err:?}"));
        }
    }
    let db = db::Db::open(&db_path)
        .unwrap_or_else(|err| panic!("Не удалось открыть базу данных {db_path:?}: {err:?}"));

    let intents = GatewayIntents::GUILD_MESSAGES
        | GatewayIntents::MESSAGE_CONTENT
        | GatewayIntents::GUILDS
        | GatewayIntents::GUILD_VOICE_STATES
        | GatewayIntents::GUILD_PRESENCES
        | GatewayIntents::GUILD_MESSAGE_REACTIONS;

    let test_guild_id: Option<GuildId> = match std::env::var("GUILD_ID") {
        Ok(val) => {
            if val.trim().is_empty() {
                None
            } else {
                let id = val
                    .trim()
                    .parse::<u64>()
                    .expect("GUILD_ID обязательно должен быть числом");
                Some(GuildId::new(id))
            }
        }
        Err(std::env::VarError::NotPresent) => None,
        Err(err) => panic!("Ошибка чтения GUILD_ID: {err:?}"),
    };

    let mut client = Client::builder(&token, intents)
        .event_handler(Handler { test_guild_id })
        .await
        .expect("Ошибка в создании клиента");

    let db = Arc::new(db);
    client.data.write().await.insert::<db::DbKey>(db.clone());
    scheduler::spawn(client.http.clone(), db, test_guild_id);
    commands::update::spawn_auto_update();

    if let Err(why) = client.start().await {
        println!("Ошибка в старте клиента: {why:?}");
    }
}

#[cfg(test)]
mod command_schema_tests {
    use super::*;
    use serde_json::Value;

    fn assert_valid_name(name: &str, path: &str) {
        assert!(
            !name.is_empty()
                && name.len() <= 32
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'),
            "недопустимое имя Discord в {path}: {name:?}"
        );
    }

    fn assert_valid_options(options: &[Value], path: &str) {
        for (index, option) in options.iter().enumerate() {
            let option_path = format!("{path}.options.{index}");
            let name = option["name"].as_str().unwrap_or_default();
            assert_valid_name(name, &option_path);
            if let Some(description) = option["description"].as_str() {
                let len = description.chars().count();
                assert!(
                    (1..=100).contains(&len),
                    "недопустимое описание Discord в {option_path}: {len} символов"
                );
            }
            if let Some(nested) = option["options"].as_array() {
                assert_valid_options(nested, &option_path);
            }
        }
    }

    #[test]
    fn registered_commands_have_valid_discord_names_and_descriptions() {
        for command in registered_commands() {
            let value = serde_json::to_value(command).unwrap();
            let name = value["name"].as_str().unwrap();
            assert_valid_name(name, name);
            if let Some(description) = value["description"].as_str() {
                let len = description.chars().count();
                assert!(
                    (1..=100).contains(&len),
                    "недопустимое описание команды /{name}: {len} символов"
                );
            }
            if let Some(options) = value["options"].as_array() {
                assert_valid_options(options, &format!("/{name}"));
            }
        }
    }

    #[test]
    fn settings_timezone_subcommand_uses_value_option() {
        let value = serde_json::to_value(commands::settings::register()).unwrap();
        let options = value["options"].as_array().unwrap();
        let timezone = options
            .iter()
            .find(|option| option["name"] == "timezone")
            .expect("subcommand timezone");
        let nested = timezone["options"].as_array().unwrap();
        assert_eq!(nested.len(), 1);
        assert_eq!(nested[0]["name"], "value");
    }
}
