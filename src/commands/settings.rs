use crate::db::{Db, DbKey, GuildSettings};
use chrono_tz::Tz;
use serenity::all::{
    ChannelType, CommandInteraction, CommandOptionType, Context, CreateCommand,
    CreateCommandOption, CreateEmbed, CreateInteractionResponse, CreateInteractionResponseMessage,
    PartialChannel, Permissions, ResolvedOption, ResolvedValue, Role,
};
use std::sync::Arc;

const DAY_NAMES: [&str; 7] = [
    "понедельник",
    "вторник",
    "среда",
    "четверг",
    "пятница",
    "суббота",
    "воскресенье",
];

fn subcommand_option(name: &str, description: &str) -> CreateCommandOption {
    CreateCommandOption::new(CommandOptionType::SubCommand, name, description)
}

pub fn register() -> CreateCommand {
    CreateCommand::new("settings")
        .description("Настройки бота для сервера")
        .default_member_permissions(Permissions::MANAGE_GUILD)
        .dm_permission(false)
        .add_option(subcommand_option(
            "view",
            "Показать текущие настройки сервера",
        ))
        .add_option(
            subcommand_option("voice-channel", "Канал для уведомлений о голосовых каналах")
                .add_sub_option(
                    CreateCommandOption::new(
                        CommandOptionType::Channel,
                        "channel",
                        "Текстовый канал",
                    )
                    .required(true)
                    .channel_types(vec![ChannelType::Text, ChannelType::News]),
                ),
        )
        .add_option(
            subcommand_option("movie-channel", "Канал для анонсов киномарафона").add_sub_option(
                CreateCommandOption::new(CommandOptionType::Channel, "channel", "Текстовый канал")
                    .required(true)
                    .channel_types(vec![ChannelType::Text, ChannelType::News]),
            ),
        )
        .add_option(
            subcommand_option(
                "movie-voice-channel",
                "Голосовой канал для события киномарафона",
            )
            .add_sub_option(
                CreateCommandOption::new(CommandOptionType::Channel, "channel", "Голосовой канал")
                    .required(true)
                    .channel_types(vec![ChannelType::Voice, ChannelType::Stage]),
            ),
        )
        .add_option(
            subcommand_option("crowd-threshold", "Порог сбора людей в голосовом канале")
                .add_sub_option(
                    CreateCommandOption::new(
                        CommandOptionType::Integer,
                        "value",
                        "Минимальное количество людей",
                    )
                    .required(true)
                    .min_int_value(1)
                    .max_int_value(100),
                ),
        )
        .add_option(
            subcommand_option("game-threshold", "Порог совместной игры в голосовом канале")
                .add_sub_option(
                    CreateCommandOption::new(
                        CommandOptionType::Integer,
                        "value",
                        "Минимальное количество игроков",
                    )
                    .required(true)
                    .min_int_value(1)
                    .max_int_value(100),
                ),
        )
        .add_option(
            subcommand_option(
                "reaction-threshold",
                "Порог реакций для отмены/переноса киномарафона",
            )
            .add_sub_option(
                CreateCommandOption::new(
                    CommandOptionType::Integer,
                    "value",
                    "Количество одинаковых реакций",
                )
                .required(true)
                .min_int_value(1)
                .max_int_value(100),
            ),
        )
        .add_option(
            subcommand_option("announce-schedule", "День и время анонса киномарафона")
                .add_sub_option(day_option("День публикации анонса"))
                .add_sub_option(time_option("Время публикации анонса")),
        )
        .add_option(
            subcommand_option(
                "event-schedule",
                "Базовые день и время события киномарафона",
            )
            .add_sub_option(day_option("День события"))
            .add_sub_option(time_option("Время события")),
        )
        .add_option(
            subcommand_option("timezone", "Часовой пояс сервера").add_sub_option(
                CreateCommandOption::new(
                    CommandOptionType::String,
                    "value",
                    "IANA-таймзона, например Europe/Moscow",
                )
                .required(true),
            ),
        )
        .add_option(
            subcommand_option("duration", "Длительность события киномарафона").add_sub_option(
                CreateCommandOption::new(
                    CommandOptionType::Integer,
                    "minutes",
                    "Длительность в минутах (15–1440)",
                )
                .required(true)
                .min_int_value(15)
                .max_int_value(1440),
            ),
        )
        .add_option(
            subcommand_option("ping", "Кого пинговать в анонсе киномарафона")
                .add_sub_option(
                    CreateCommandOption::new(
                        CommandOptionType::Boolean,
                        "everyone",
                        "Пинг @here (true/false)",
                    )
                    .required(false),
                )
                .add_sub_option(
                    CreateCommandOption::new(CommandOptionType::Role, "role", "Пинг роли")
                        .required(false),
                )
                .add_sub_option(
                    CreateCommandOption::new(
                        CommandOptionType::Boolean,
                        "remove-role",
                        "Убрать пинг роли",
                    )
                    .required(false),
                ),
        )
}

fn day_option(description: &str) -> CreateCommandOption {
    CreateCommandOption::new(CommandOptionType::String, "day", description)
        .required(false)
        .add_string_choice("Понедельник", "1")
        .add_string_choice("Вторник", "2")
        .add_string_choice("Среда", "3")
        .add_string_choice("Четверг", "4")
        .add_string_choice("Пятница", "5")
        .add_string_choice("Суббота", "6")
        .add_string_choice("Воскресенье", "7")
}

fn time_option(description: &str) -> CreateCommandOption {
    CreateCommandOption::new(CommandOptionType::String, "time", description)
        .required(false)
        .min_length(5)
        .max_length(5)
}

async fn get_db(ctx: &Context) -> Option<Arc<Db>> {
    let data = ctx.data.read().await;
    data.get::<DbKey>().cloned()
}

fn has_manage_permissions(ctx: &Context, interaction: &CommandInteraction) -> bool {
    let required = Permissions::MANAGE_GUILD | Permissions::ADMINISTRATOR;

    if let Some(perms) = interaction
        .member
        .as_ref()
        .and_then(|member| member.permissions)
    {
        return perms.intersects(required);
    }

    let Some(guild_id) = interaction.guild_id else {
        return false;
    };
    let Some(guild) = ctx.cache.guild(guild_id) else {
        return false;
    };
    let Some(member) = interaction.member.as_deref() else {
        return false;
    };

    let perms = match guild.channels.get(&interaction.channel_id) {
        Some(channel) => guild.user_permissions_in(channel, member),
        None => guild.member_permissions(member),
    };
    perms.intersects(required)
}

fn string_option<'a>(options: &'a [ResolvedOption<'a>], name: &str) -> Option<&'a str> {
    options
        .iter()
        .find(|opt| opt.name == name)
        .and_then(|opt| match opt.value {
            ResolvedValue::String(value) => Some(value),
            _ => None,
        })
}

fn integer_option(options: &[ResolvedOption<'_>], name: &str) -> Option<i64> {
    options
        .iter()
        .find(|opt| opt.name == name)
        .and_then(|opt| match opt.value {
            ResolvedValue::Integer(value) => Some(value),
            _ => None,
        })
}

fn boolean_option(options: &[ResolvedOption<'_>], name: &str) -> Option<bool> {
    options
        .iter()
        .find(|opt| opt.name == name)
        .and_then(|opt| match opt.value {
            ResolvedValue::Boolean(value) => Some(value),
            _ => None,
        })
}

fn channel_option<'a>(options: &'a [ResolvedOption<'a>], name: &str) -> Option<&'a PartialChannel> {
    options
        .iter()
        .find(|opt| opt.name == name)
        .and_then(|opt| match opt.value {
            ResolvedValue::Channel(channel) => Some(channel),
            _ => None,
        })
}

fn role_option<'a>(options: &'a [ResolvedOption<'a>], name: &str) -> Option<&'a Role> {
    options
        .iter()
        .find(|opt| opt.name == name)
        .and_then(|opt| match opt.value {
            ResolvedValue::Role(role) => Some(role),
            _ => None,
        })
}

fn is_text_channel(kind: ChannelType) -> bool {
    matches!(kind, ChannelType::Text | ChannelType::News)
}

fn is_voice_channel(kind: ChannelType) -> bool {
    matches!(kind, ChannelType::Voice | ChannelType::Stage)
}

fn parse_day(value: &str) -> Option<u8> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "mon" | "monday" | "пн" => Some(1),
        "2" | "tue" | "tuesday" | "вт" => Some(2),
        "3" | "wed" | "wednesday" | "ср" => Some(3),
        "4" | "thu" | "thursday" | "чт" => Some(4),
        "5" | "fri" | "friday" | "пт" => Some(5),
        "6" | "sat" | "saturday" | "сб" => Some(6),
        "7" | "sun" | "sunday" | "вс" => Some(7),
        _ => None,
    }
}

fn parse_time(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let (hours, minutes) = trimmed.split_once(':')?;
    if hours.len() != 2 || minutes.len() != 2 {
        return None;
    }
    let hours: u32 = hours.parse().ok()?;
    let minutes: u32 = minutes.parse().ok()?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    Some(format!("{hours:02}:{minutes:02}"))
}

fn day_name(day: u8) -> &'static str {
    DAY_NAMES
        .get(day.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("неизвестно")
}

fn format_channel(channel_id: Option<u64>) -> String {
    match channel_id {
        Some(id) => format!("<#{id}>"),
        None => "не задан".to_string(),
    }
}

fn build_settings_embed(settings: &GuildSettings) -> CreateEmbed {
    let voice_channel = match settings.voice_announce_channel_id {
        Some(id) => format!("<#{id}>"),
        None => "не задан (используется `VOICE_ANNOUNCE_CHANNEL_ID` из `.env`)".to_string(),
    };

    let ping_text = match (settings.ping_everyone, settings.ping_role_id) {
        (true, Some(role_id)) => format!("@here и <@&{role_id}>"),
        (true, None) => "@here".to_string(),
        (false, Some(role_id)) => format!("<@&{role_id}>"),
        (false, None) => "без пинга".to_string(),
    };

    CreateEmbed::new()
        .title("⚙️ Настройки сервера")
        .color(0x3498DB)
        .field("Канал уведомлений о войсе", voice_channel, false)
        .field(
            "Канал анонсов кино",
            format_channel(settings.movie_announce_channel_id),
            true,
        )
        .field(
            "Голосовой канал кино",
            format_channel(settings.movie_voice_channel_id),
            true,
        )
        .field(
            "Порог сбора людей",
            settings.crowd_threshold.to_string(),
            true,
        )
        .field(
            "Порог совместной игры",
            settings.game_threshold.to_string(),
            true,
        )
        .field(
            "Порог реакций",
            settings.reaction_threshold.to_string(),
            true,
        )
        .field(
            "Анонс киномарафона",
            format!(
                "{}, {} ({})",
                day_name(settings.announce_day),
                settings.announce_time,
                settings.timezone
            ),
            false,
        )
        .field(
            "Базовое событие киномарафона",
            format!(
                "{}, {} ({})",
                day_name(settings.event_day),
                settings.event_time,
                settings.timezone
            ),
            false,
        )
        .field(
            "Длительность события",
            format!("{} мин", settings.event_duration_minutes),
            true,
        )
        .field("Пинг в анонсе", ping_text, true)
}

async fn respond_ephemeral(
    ctx: &Context,
    interaction: &CommandInteraction,
    message: CreateInteractionResponseMessage,
) {
    let response = CreateInteractionResponse::Message(message.ephemeral(true));
    if let Err(err) = interaction.create_response(&ctx.http, response).await {
        eprintln!("Ошибка ответа на /settings: {err:?}");
    }
}

async fn respond_error(ctx: &Context, interaction: &CommandInteraction, text: &str) {
    respond_ephemeral(
        ctx,
        interaction,
        CreateInteractionResponseMessage::new().content(format!("❌ {text}")),
    )
    .await;
}

async fn respond_success(ctx: &Context, interaction: &CommandInteraction, text: &str) {
    respond_ephemeral(
        ctx,
        interaction,
        CreateInteractionResponseMessage::new().content(format!("✅ {text}")),
    )
    .await;
}

pub async fn run(ctx: &Context, interaction: &CommandInteraction) {
    let Some(guild_id) = interaction.guild_id else {
        respond_error(ctx, interaction, "Команда доступна только на сервере.").await;
        return;
    };

    if !has_manage_permissions(ctx, interaction) {
        respond_error(
            ctx,
            interaction,
            "Недостаточно прав. Нужно право «Управление сервером» или «Администратор».",
        )
        .await;
        return;
    }

    let Some(db) = get_db(ctx).await else {
        respond_error(ctx, interaction, "База данных недоступна.").await;
        return;
    };

    let mut settings = match db.get_or_create_settings(guild_id.get()) {
        Ok(settings) => settings,
        Err(err) => {
            eprintln!("Ошибка загрузки настроек: {err:?}");
            respond_error(ctx, interaction, "Не удалось загрузить настройки.").await;
            return;
        }
    };

    let Some(first) = interaction.data.options().into_iter().next() else {
        respond_error(ctx, interaction, "Не указано действие.").await;
        return;
    };
    let subcommand = first.name;
    let ResolvedValue::SubCommand(options) = first.value else {
        respond_error(ctx, interaction, "Неизвестное действие.").await;
        return;
    };

    let success_text: String;

    match subcommand {
        "view" => {
            respond_ephemeral(
                ctx,
                interaction,
                CreateInteractionResponseMessage::new().embed(build_settings_embed(&settings)),
            )
            .await;
            return;
        }
        "voice-channel" => {
            let Some(channel) = channel_option(&options, "channel") else {
                respond_error(ctx, interaction, "Укажите текстовый канал.").await;
                return;
            };
            if !is_text_channel(channel.kind) {
                respond_error(ctx, interaction, "Канал должен быть текстовым.").await;
                return;
            }
            settings.voice_announce_channel_id = Some(channel.id.get());
            success_text = format!("Канал уведомлений о войсе установлен: <#{}>.", channel.id);
        }
        "movie-channel" => {
            let Some(channel) = channel_option(&options, "channel") else {
                respond_error(ctx, interaction, "Укажите текстовый канал.").await;
                return;
            };
            if !is_text_channel(channel.kind) {
                respond_error(ctx, interaction, "Канал должен быть текстовым.").await;
                return;
            }
            settings.movie_announce_channel_id = Some(channel.id.get());
            success_text = format!("Канал анонсов кино установлен: <#{}>.", channel.id);
        }
        "movie-voice-channel" => {
            let Some(channel) = channel_option(&options, "channel") else {
                respond_error(ctx, interaction, "Укажите голосовой канал.").await;
                return;
            };
            if !is_voice_channel(channel.kind) {
                respond_error(ctx, interaction, "Канал должен быть голосовым.").await;
                return;
            }
            settings.movie_voice_channel_id = Some(channel.id.get());
            success_text = format!(
                "Голосовой канал киномарафона установлен: <#{}>.",
                channel.id
            );
        }
        "crowd-threshold" => {
            let Some(value) = integer_option(&options, "value") else {
                respond_error(ctx, interaction, "Укажите порог сбора.").await;
                return;
            };
            if !(1..=100).contains(&value) {
                respond_error(ctx, interaction, "Порог должен быть от 1 до 100.").await;
                return;
            }
            settings.crowd_threshold = value as u32;
            success_text = format!("Порог сбора людей установлен: {value}.");
        }
        "game-threshold" => {
            let Some(value) = integer_option(&options, "value") else {
                respond_error(ctx, interaction, "Укажите порог совместной игры.").await;
                return;
            };
            if !(1..=100).contains(&value) {
                respond_error(ctx, interaction, "Порог должен быть от 1 до 100.").await;
                return;
            }
            settings.game_threshold = value as u32;
            success_text = format!("Порог совместной игры установлен: {value}.");
        }
        "reaction-threshold" => {
            let Some(value) = integer_option(&options, "value") else {
                respond_error(ctx, interaction, "Укажите порог реакций.").await;
                return;
            };
            if !(1..=100).contains(&value) {
                respond_error(ctx, interaction, "Порог должен быть от 1 до 100.").await;
                return;
            }
            settings.reaction_threshold = value as u32;
            success_text = format!("Порог реакций установлен: {value}.");
        }
        "announce-schedule" => {
            let day = string_option(&options, "day");
            let time = string_option(&options, "time");
            if day.is_none() && time.is_none() {
                respond_error(ctx, interaction, "Укажите день и/или время анонса.").await;
                return;
            }
            if let Some(day_value) = day {
                let Some(parsed) = parse_day(day_value) else {
                    respond_error(ctx, interaction, "Некорректный день недели.").await;
                    return;
                };
                settings.announce_day = parsed;
            }
            if let Some(time_value) = time {
                let Some(parsed) = parse_time(time_value) else {
                    respond_error(ctx, interaction, "Время должно быть в формате ЧЧ:ММ.").await;
                    return;
                };
                settings.announce_time = parsed;
            }
            success_text = format!(
                "Расписание анонса: {}, {}.",
                day_name(settings.announce_day),
                settings.announce_time
            );
        }
        "event-schedule" => {
            let day = string_option(&options, "day");
            let time = string_option(&options, "time");
            if day.is_none() && time.is_none() {
                respond_error(ctx, interaction, "Укажите день и/или время события.").await;
                return;
            }
            if let Some(day_value) = day {
                let Some(parsed) = parse_day(day_value) else {
                    respond_error(ctx, interaction, "Некорректный день недели.").await;
                    return;
                };
                settings.event_day = parsed;
            }
            if let Some(time_value) = time {
                let Some(parsed) = parse_time(time_value) else {
                    respond_error(ctx, interaction, "Время должно быть в формате ЧЧ:ММ.").await;
                    return;
                };
                settings.event_time = parsed;
            }
            success_text = format!(
                "Расписание события: {}, {}.",
                day_name(settings.event_day),
                settings.event_time
            );
        }
        "timezone" => {
            let Some(value) = string_option(&options, "value") else {
                respond_error(ctx, interaction, "Укажите часовой пояс.").await;
                return;
            };
            let Ok(tz) = value.parse::<Tz>() else {
                respond_error(
                    ctx,
                    interaction,
                    "Неизвестный часовой пояс. Пример: Europe/Moscow.",
                )
                .await;
                return;
            };
            settings.timezone = tz.name().to_string();
            success_text = format!("Часовой пояс установлен: {}.", settings.timezone);
        }
        "duration" => {
            let Some(minutes) = integer_option(&options, "minutes") else {
                respond_error(ctx, interaction, "Укажите длительность в минутах.").await;
                return;
            };
            if !(15..=1440).contains(&minutes) {
                respond_error(
                    ctx,
                    interaction,
                    "Длительность должна быть от 15 до 1440 минут.",
                )
                .await;
                return;
            }
            settings.event_duration_minutes = minutes as u32;
            success_text = format!("Длительность события установлена: {minutes} мин.");
        }
        "ping" => {
            let everyone = boolean_option(&options, "everyone");
            let role = role_option(&options, "role");
            let remove_role = boolean_option(&options, "remove-role");
            if everyone.is_none() && role.is_none() && remove_role.is_none() {
                respond_error(
                    ctx,
                    interaction,
                    "Укажите `everyone`, `role` или `remove-role`.",
                )
                .await;
                return;
            }
            if let Some(value) = everyone {
                settings.ping_everyone = value;
            }
            if let Some(role) = role {
                settings.ping_role_id = Some(role.id.get());
            }
            if remove_role == Some(true) {
                settings.ping_role_id = None;
            }
            let ping_text = match (settings.ping_everyone, settings.ping_role_id) {
                (true, Some(role_id)) => format!("@here и <@&{role_id}>"),
                (true, None) => "@here".to_string(),
                (false, Some(role_id)) => format!("<@&{role_id}>"),
                (false, None) => "без пинга".to_string(),
            };
            success_text = format!("Пинг в анонсе: {ping_text}.");
        }
        _ => {
            respond_error(ctx, interaction, "Неизвестное действие.").await;
            return;
        }
    }

    if let Err(err) = db.update_settings(&settings) {
        eprintln!("Ошибка сохранения настроек: {err:?}");
        respond_error(ctx, interaction, "Не удалось сохранить настройки.").await;
        return;
    }

    respond_success(ctx, interaction, &success_text).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_parser_accepts_valid_values() {
        assert_eq!(parse_time("18:00").as_deref(), Some("18:00"));
        assert_eq!(parse_time("7:05"), None);
        assert_eq!(parse_time("07:05").as_deref(), Some("07:05"));
        assert_eq!(parse_time("23:59").as_deref(), Some("23:59"));
        assert_eq!(parse_time("00:00").as_deref(), Some("00:00"));
    }

    #[test]
    fn time_parser_rejects_invalid_values() {
        assert_eq!(parse_time("24:00"), None);
        assert_eq!(parse_time("12:60"), None);
        assert_eq!(parse_time("12-30"), None);
        assert_eq!(parse_time("1:00"), None);
        assert_eq!(parse_time("abc"), None);
    }

    #[test]
    fn day_parser_supports_choices_and_names() {
        assert_eq!(parse_day("1"), Some(1));
        assert_eq!(parse_day("5"), Some(5));
        assert_eq!(parse_day("7"), Some(7));
        assert_eq!(parse_day("fri"), Some(5));
        assert_eq!(parse_day("сб"), Some(6));
        assert_eq!(parse_day("8"), None);
        assert_eq!(parse_day("funday"), None);
    }

    #[test]
    fn channel_kind_validation() {
        assert!(is_text_channel(ChannelType::Text));
        assert!(is_text_channel(ChannelType::News));
        assert!(!is_text_channel(ChannelType::Voice));
        assert!(is_voice_channel(ChannelType::Voice));
        assert!(is_voice_channel(ChannelType::Stage));
        assert!(!is_voice_channel(ChannelType::Text));
    }
}
