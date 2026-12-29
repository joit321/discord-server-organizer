use crate::db::{DbKey, GuildSettings};
use serenity::all::{
    ActivityType, ChannelId, Context, CreateAllowedMentions, CreateMessage, GuildId, VoiceState,
};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Минимальный интервал между повторными уведомлениями об одном и том же
/// голосовом канале/игре. Защищает от спама, когда люди заходят и выходят.
const ALERT_COOLDOWN: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Default)]
struct AlertGate {
    /// Уже уведомили о текущем «выше порога» состоянии.
    active: bool,
    /// Когда последний раз отправляли уведомление.
    last_sent: Option<Instant>,
}

// Ключ антиспама — (GuildId, ChannelId), чтобы разные серверы не мешали друг другу
static CROWD_GATES: LazyLock<Mutex<HashMap<(GuildId, ChannelId), AlertGate>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

static GAME_GATES: LazyLock<Mutex<HashMap<(GuildId, ChannelId, String), AlertGate>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Пропускает уведомление только при переходе «ниже порога → выше порога»
/// и не чаще одного раза за `cooldown`.
fn gate_allows(gate: &mut AlertGate, now: Instant, cooldown: Duration) -> bool {
    if gate.active {
        return false;
    }
    // Состояние «выше порога» фиксируем даже при подавлении по кулдауну,
    // чтобы не слать повторные сообщения на каждый тик, пока люди остаются в канале.
    gate.active = true;
    let allowed = gate
        .last_sent
        .map(|last| now.saturating_duration_since(last) >= cooldown)
        .unwrap_or(true);
    if allowed {
        gate.last_sent = Some(now);
    }
    allowed
}

struct ChannelSnapshot {
    name: String,
    human_count: usize,
    games_count: HashMap<String, usize>,
}

/// Берём ID текстового канала из настроек гильдии, а при отсутствии — из `.env`
/// (`VOICE_ANNOUNCE_CHANNEL_ID`) для обратной совместимости.
fn resolve_announce_channel(settings: &GuildSettings) -> Option<ChannelId> {
    if let Some(id) = settings.voice_announce_channel_id {
        return Some(ChannelId::new(id));
    }

    let raw = std::env::var("VOICE_ANNOUNCE_CHANNEL_ID").ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    match trimmed.parse::<u64>() {
        Ok(id) => Some(ChannelId::new(id)),
        Err(err) => {
            crate::log_error!("Invalid VOICE_ANNOUNCE_CHANNEL_ID: {err}");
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
    crowd_threshold: usize,
    game_threshold: usize,
    now: Instant,
    cooldown: Duration,
) -> Vec<String> {
    let crowd_threshold = crowd_threshold.max(1);
    let game_threshold = game_threshold.max(1);

    let mut messages = Vec::new();

    // 1. Сбор людей в канале
    {
        let mut gates = CROWD_GATES.lock().unwrap();
        let gate = gates.entry((guild_id, channel_id)).or_default();

        if snapshot.human_count >= crowd_threshold {
            if gate_allows(gate, now, cooldown) {
                messages.push(format!(
                    "@here В голосовом канале **{}** собралось уже **{}** чел. — присоединяйся!",
                    snapshot.name, snapshot.human_count
                ));
            }
        } else {
            gate.active = false;
        }
    }

    // 2. Совместная игра в канале
    {
        let mut gates = GAME_GATES.lock().unwrap();

        // Сначала сбрасываем активные «замки» для игр, которых больше нет компанией.
        for ((g_id, ch_id, game), gate) in gates.iter_mut() {
            if *g_id != guild_id || *ch_id != channel_id {
                continue;
            }
            let count = snapshot.games_count.get(game).copied().unwrap_or(0);
            if count < game_threshold {
                gate.active = false;
            }
        }

        for (game_name, count) in &snapshot.games_count {
            if *count < game_threshold {
                continue;
            }
            let key = (guild_id, channel_id, game_name.clone());
            let gate = gates.entry(key).or_default();
            if gate_allows(gate, now, cooldown) {
                messages.push(format!(
                    "@here В канале **{}** уже **{}** чел. вместе играют в **{}**! Залетай в пати!",
                    snapshot.name, count, game_name
                ));
            }
        }

        // Убираем только неактивные записи, кулдаун которых уже истёк.
        gates.retain(|(g_id, ch_id, _), gate| {
            if *g_id != guild_id || *ch_id != channel_id {
                return true;
            }
            gate.active
                || gate
                    .last_sent
                    .map(|last| now.saturating_duration_since(last) < cooldown)
                    .unwrap_or(false)
        });
    }

    messages
}

async fn load_settings(ctx: &Context, guild_id: GuildId) -> GuildSettings {
    let db = {
        let data = ctx.data.read().await;
        data.get::<DbKey>().cloned()
    };

    match db {
        Some(db) => db
            .get_or_create_settings(guild_id.get())
            .unwrap_or_else(|err| {
                crate::log_error!("Voice radar: failed to load guild settings: {err:?}");
                GuildSettings::defaults(guild_id.get())
            }),
        None => GuildSettings::defaults(guild_id.get()),
    }
}

pub async fn on_voice_update(ctx: &Context, old: &Option<VoiceState>, new: &VoiceState) {
    let Some(guild_id) = new.guild_id else {
        return;
    };

    let settings = load_settings(ctx, guild_id).await;
    let Some(target_channel) = resolve_announce_channel(&settings) else {
        return;
    };

    let crowd_threshold = settings.crowd_threshold as usize;
    let game_threshold = settings.game_threshold as usize;
    let now = Instant::now();

    for channel_id in collect_affected_channels(old, new) {
        let Some(snapshot) = read_channel_snapshot(ctx, guild_id, channel_id) else {
            continue;
        };

        let messages = evaluate_alerts(
            guild_id,
            channel_id,
            &snapshot,
            crowd_threshold,
            game_threshold,
            now,
            ALERT_COOLDOWN,
        );

        for text in messages {
            let msg = CreateMessage::new()
                .content(text)
                .allowed_mentions(CreateAllowedMentions::new().everyone(true));

            if let Err(err) = target_channel.send_message(&ctx.http, msg).await {
                crate::log_error!("Voice radar: failed to send voice alert: {err:?}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(human_count: usize, games: &[(&str, usize)]) -> ChannelSnapshot {
        ChannelSnapshot {
            name: "Тестовый войс".to_string(),
            human_count,
            games_count: games
                .iter()
                .map(|(name, count)| ((*name).to_string(), *count))
                .collect(),
        }
    }

    fn alert(
        guild: GuildId,
        channel: ChannelId,
        snap: &ChannelSnapshot,
        crowd_threshold: usize,
        game_threshold: usize,
        now: Instant,
    ) -> Vec<String> {
        evaluate_alerts(
            guild,
            channel,
            snap,
            crowd_threshold,
            game_threshold,
            now,
            ALERT_COOLDOWN,
        )
    }

    #[test]
    fn crowd_alert_uses_threshold_and_resets_after_falling_below() {
        let guild = GuildId::new(910_001);
        let channel = ChannelId::new(1);
        let now = Instant::now();

        // Ниже порога — молчим.
        assert!(alert(guild, channel, &snapshot(2, &[]), 3, 2, now).is_empty());
        // Достигли порога — одно уведомление.
        let alerts = alert(guild, channel, &snapshot(3, &[]), 3, 2, now);
        assert_eq!(alerts.len(), 1);
        assert!(alerts[0].contains("**3**"));
        // Повторно при том же составе — без спама.
        assert!(alert(guild, channel, &snapshot(4, &[]), 3, 2, now).is_empty());
        // Упали ниже порога и снова поднялись в пределах кулдауна — не спамим.
        assert!(alert(guild, channel, &snapshot(2, &[]), 3, 2, now).is_empty());
        assert!(
            alert(
                guild,
                channel,
                &snapshot(3, &[]),
                3,
                2,
                now + Duration::from_secs(60)
            )
            .is_empty()
        );
        // После кулдауна новое срабатывание снова разрешено.
        let later = now + ALERT_COOLDOWN + Duration::from_secs(1);
        assert!(alert(guild, channel, &snapshot(2, &[]), 3, 2, later).is_empty());
        assert_eq!(
            alert(guild, channel, &snapshot(3, &[]), 3, 2, later).len(),
            1
        );
    }

    #[test]
    fn game_alert_uses_threshold_and_is_independent_from_crowd() {
        let guild = GuildId::new(910_002);
        let channel = ChannelId::new(2);
        let now = Instant::now();

        // Людей меньше порога сбора, но игроков достаточно для игры.
        let alerts = alert(guild, channel, &snapshot(2, &[("Dota 2", 2)]), 3, 2, now);
        assert_eq!(alerts.len(), 1);
        assert!(alerts[0].contains("Dota 2"));

        // Повтор не спамит.
        assert!(alert(guild, channel, &snapshot(2, &[("Dota 2", 2)]), 3, 2, now).is_empty());

        // Игроков мало — состояние сбрасывается; возврат в пределах кулдауна подавляется.
        assert!(alert(guild, channel, &snapshot(2, &[("Dota 2", 1)]), 3, 2, now).is_empty());
        assert!(
            alert(
                guild,
                channel,
                &snapshot(2, &[("Dota 2", 2)]),
                3,
                2,
                now + Duration::from_secs(60)
            )
            .is_empty()
        );
        // После кулдауна игра снова уведомляет.
        let later = now + ALERT_COOLDOWN + Duration::from_secs(1);
        assert!(alert(guild, channel, &snapshot(2, &[("Dota 2", 1)]), 3, 2, later).is_empty());
        assert_eq!(
            alert(guild, channel, &snapshot(2, &[("Dota 2", 2)]), 3, 2, later).len(),
            1
        );
    }

    #[test]
    fn crowd_and_game_alerts_can_fire_together() {
        let guild = GuildId::new(910_003);
        let channel = ChannelId::new(3);
        let now = Instant::now();

        let alerts = alert(guild, channel, &snapshot(3, &[("Minecraft", 3)]), 3, 2, now);
        assert_eq!(alerts.len(), 2);
    }

    #[test]
    fn changed_threshold_affects_next_evaluation() {
        let guild = GuildId::new(910_004);
        let channel = ChannelId::new(4);
        let now = Instant::now();

        assert!(alert(guild, channel, &snapshot(4, &[]), 5, 2, now).is_empty());
        assert_eq!(alert(guild, channel, &snapshot(4, &[]), 4, 2, now).len(), 1);
    }

    #[test]
    fn different_channels_and_guilds_have_independent_cooldowns() {
        let guild_a = GuildId::new(910_005);
        let guild_b = GuildId::new(910_006);
        let channel = ChannelId::new(5);
        let now = Instant::now();

        assert_eq!(
            alert(guild_a, channel, &snapshot(3, &[]), 3, 2, now).len(),
            1
        );
        assert_eq!(
            alert(guild_b, channel, &snapshot(3, &[]), 3, 2, now).len(),
            1
        );
        assert!(
            alert(guild_a, ChannelId::new(6), &snapshot(3, &[]), 3, 2, now).is_empty() == false
        );
    }
}
