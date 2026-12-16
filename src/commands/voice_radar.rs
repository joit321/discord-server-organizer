use serenity::all::{
    ActivityType, ChannelId, Context, CreateAllowedMentions, CreateMessage, GuildId, VoiceState,
};
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

// Количество людей в одном канале или игре для уведомления
const CROWD_THRESHOLD: usize = 1;
const GAME_PARTY_THRESHOLD: usize = 1;

// Ключ антиспама — (GuildId, ChannelId), чтобы разные серверы не мешали друг другу
static NOTIFIED_CROWD: LazyLock<Mutex<HashSet<(GuildId, ChannelId)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

static NOTIFIED_GAMES: LazyLock<Mutex<HashSet<(GuildId, ChannelId, String)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

struct ChannelSnapshot {
    name: String,
    human_count: usize,
    games_count: HashMap<String, usize>,
}

/// Берём ID текстового канала из .env (`VOICE_ANNOUNCE_CHANNEL_ID`).
/// Если задан `test_guild_id`, работаем только для этого сервера.
fn resolve_announce_channel(
    event_guild: GuildId,
    test_guild: Option<GuildId>,
) -> Option<ChannelId> {
    if let Some(allowed_guild) = test_guild {
        if event_guild != allowed_guild {
            return None;
        }
    }

    let raw = std::env::var("VOICE_ANNOUNCE_CHANNEL_ID").ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    match trimmed.parse::<u64>() {
        Ok(id) => Some(ChannelId::new(id)),
        Err(err) => {
            eprintln!("Некорректный VOICE_ANNOUNCE_CHANNEL_ID: {err}");
            None
        }
    }
}

/// Собираем список каналов, которые могли измениться при событии VoiceStateUpdate:
/// новый канал (куда зашёл) и старый канал (откуда вышел).
fn collect_affected_channels(old: &Option<VoiceState>, new: &VoiceState) -> Vec<ChannelId> {
    let mut channels = Vec::new();

    if let Some(new_ch) = new.channel_id {
        channels.push(new_ch);
    }

    if let Some(old_ch) = old.as_ref().and_then(|s| s.channel_id) {
        if !channels.contains(&old_ch) {
            channels.push(old_ch);
        }
    }

    channels
}

/// Синхронно читаем кэш сервера и считаем людей + игры в конкретном голосовом канале.
fn read_channel_snapshot(
    ctx: &Context,
    guild_id: GuildId,
    channel_id: ChannelId,
) -> Option<ChannelSnapshot> {
    let guild = ctx.cache.guild(guild_id)?;

    let name = guild
        .channels
        .get(&channel_id)
        .map(|c| c.name.clone())
        .unwrap_or_else(|| "Голосовой канал".to_string());

    let mut human_count = 0usize;
    let mut games_count: HashMap<String, usize> = HashMap::new();

    for (user_id, voice_state) in &guild.voice_states {
        if voice_state.channel_id != Some(channel_id) {
            continue;
        }

        let is_bot = guild
            .members
            .get(user_id)
            .map(|m| m.user.bot)
            .unwrap_or(false);
        if is_bot {
            continue;
        }

        human_count += 1;

        if let Some(presence) = guild.presences.get(user_id) {
            for activity in &presence.activities {
                if activity.kind == ActivityType::Playing {
                    *games_count.entry(activity.name.clone()).or_insert(0) += 1;
                }
            }
        }
    }

    Some(ChannelSnapshot {
        name,
        human_count,
        games_count,
    })
}

/// Проверяем условия уведомлений и обновляем «замки» антиспама.
fn evaluate_alerts(
    guild_id: GuildId,
    channel_id: ChannelId,
    snapshot: &ChannelSnapshot,
) -> Vec<String> {
    let mut messages = Vec::new();

    // 1. Сбор людей в канале
    {
        let mut notified_crowd = NOTIFIED_CROWD.lock().unwrap();
        let key = (guild_id, channel_id);

        if snapshot.human_count >= CROWD_THRESHOLD {
            if notified_crowd.insert(key) {
                messages.push(format!(
                    "@here В голосовом канале **{}** собралось уже **{}** чел. — присоединяйся!",
                    snapshot.name, snapshot.human_count
                ));
            }
        } else {
            notified_crowd.remove(&key);
        }
    }

    // 2. Совместная игра в канале
    {
        let mut notified_games = NOTIFIED_GAMES.lock().unwrap();

        for (game_name, count) in &snapshot.games_count {
            let key = (guild_id, channel_id, game_name.clone());
            if *count >= GAME_PARTY_THRESHOLD {
                if notified_games.insert(key) {
                    messages.push(format!(
                        "@here В канале **{}** уже **{}** чел. вместе играют в **{}**! Залетай в пати!",
                        snapshot.name, count, game_name
                    ));
                }
            } else {
                notified_games.remove(&key);
            }
        }

        // Убираем записи об играх, в которые в этом канале больше не играют компанией
        notified_games.retain(|(g_id, ch_id, game)| {
            if *g_id != guild_id || *ch_id != channel_id {
                return true;
            }
            snapshot.games_count.get(game).copied().unwrap_or(0) >= GAME_PARTY_THRESHOLD
        });
    }

    messages
}

pub async fn on_voice_update(
    ctx: &Context,
    old: &Option<VoiceState>,
    new: &VoiceState,
    test_guild_id: Option<GuildId>,
) {
    let Some(guild_id) = new.guild_id else {
        return;
    };

    let Some(target_channel) = resolve_announce_channel(guild_id, test_guild_id) else {
        return;
    };

    for channel_id in collect_affected_channels(old, new) {
        let Some(snapshot) = read_channel_snapshot(ctx, guild_id, channel_id) else {
            continue;
        };

        let messages = evaluate_alerts(guild_id, channel_id, &snapshot);

        for text in messages {
            let msg = CreateMessage::new()
                .content(text)
                .allowed_mentions(CreateAllowedMentions::new().everyone(true));

            if let Err(err) = target_channel.send_message(&ctx.http, msg).await {
                eprintln!("Ошибка отправки голосового уведомления: {err:?}");
            }
        }
    }
}
