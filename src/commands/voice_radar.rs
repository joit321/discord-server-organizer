use serenity::all::{
    ActivityType, ChannelId, Context, CreateAllowedMentions, CreateMessage, VoiceState,
};
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

// ID текстового канала (например, #общий)
const ANNOUNCE_CHANNEL_ID: u64 = 1572254678199173323;

// Память отправленных уведомлений, чтобы бот не спамил при каждом клике микрофона
static NOTIFIED_CROWD: LazyLock<Mutex<HashSet<ChannelId>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

static NOTIFIED_GAMES: LazyLock<Mutex<HashSet<(ChannelId, String)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

pub async fn on_voice_update(ctx: &Context, old: &Option<VoiceState>, new: &VoiceState) {
    // Нам нужен ID сервера (guild_id) и ID канала, в который зашёл или откуда вышел человек
    let Some(guild_id) = new.guild_id else {
        return;
    };

    // Проверяем канал, в который зашли (new.channel_id), И канал, из которого могли выйти (old.channel_id)
    let mut channels_to_check = Vec::new();
    if let Some(ch) = new.channel_id {
        channels_to_check.push(ch);
    }
    if let Some(old_state) = old {
        if let Some(old_ch) = old_state.channel_id {
            if !channels_to_check.contains(&old_ch) {
                channels_to_check.push(old_ch);
            }
        }
    }

    for channel_id in channels_to_check {
        // 1. Синхронно читаем кэш сервера: считаем людей и их игры в этом канале
        let (channel_name, human_count, games_count) = {
            let Some(guild) = ctx.cache.guild(guild_id) else {
                continue;
            };

            let ch_name = guild
                .channels
                .get(&channel_id)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| "Голосовой канал".to_string());

            let mut humans = 0usize;
            let mut games: HashMap<String, usize> = HashMap::new();

            // Перебираем всех, кто сейчас сидит в голосовых каналах сервера
            for (user_id, voice_state) in &guild.voice_states {
                if voice_state.channel_id != Some(channel_id) {
                    continue;
                }

                // Пропускаем ботов (например, музыкального бота)
                if guild
                    .members
                    .get(user_id)
                    .map(|m| m.user.bot)
                    .unwrap_or(false)
                {
                    continue;
                }

                humans += 1;

                // Смотрим статус пользователя (во что он сейчас играет)
                if let Some(presence) = guild.presences.get(user_id) {
                    for activity in &presence.activities {
                        if activity.kind == ActivityType::Playing {
                            *games.entry(activity.name.clone()).or_insert(0) += 1;
                        }
                    }
                }
            }

            (ch_name, humans, games)
        };

        // 2. Проверяем Условие №1: в канале 4 или больше человек
        let mut messages_to_send = Vec::new();
        {
            let mut notified = NOTIFIED_CROWD.lock().unwrap();
            if human_count >= 4 {
                // insert() вернёт true, только если этого канала ещё не было в списке
                if notified.insert(channel_id) {
                    messages_to_send.push(format!(
                        "@here В голосовом канале **{}** собралось уже **{}** чел. — присоединяйся!",
                        channel_name, human_count
                    ));
                }
            } else {
                // Людей стало меньше 4 — сбрасываем замок для следующего сбора
                notified.remove(&channel_id);
            }
        }

        // 3. Проверяем Условие №2: 2 или больше человек играют в одну игру
        {
            let mut notified_games = NOTIFIED_GAMES.lock().unwrap();
            for (game_name, count) in &games_count {
                if *count >= 2 {
                    if notified_games.insert((channel_id, game_name.clone())) {
                        messages_to_send.push(format!(
                            "@here В канале **{}** уже **{}** чел. вместе играют в **{}**! Залетай в пати!",
                            channel_name, count, game_name
                        ));
                    }
                } else {
                    notified_games.remove(&(channel_id, game_name.clone()));
                }
            }
            // Очищаем игры, в которые в этом канале больше вообще не играют
            notified_games.retain(|(ch, g)| {
                *ch != channel_id || games_count.get(g).copied().unwrap_or(0) >= 2
            });
        }

        // 4. Отправляем накопленные уведомления в текстовый канал
        let target_channel = ChannelId::new(ANNOUNCE_CHANNEL_ID);
        for text in messages_to_send {
            let msg = CreateMessage::new()
                .content(text)
                .allowed_mentions(CreateAllowedMentions::new().everyone(true));

            if let Err(err) = target_channel.send_message(&ctx.http, msg).await {
                eprintln!("Ошибка отправки голосового уведомления: {err:?}");
            }
        }
    }
}
