use crate::db::GuildSettings;
use chrono::{
    DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveTime, TimeZone, Timelike, Utc,
};
use chrono_tz::Tz;

pub const EMOJI_CANCEL: &str = "❌";
pub const EMOJI_SATURDAY: &str = "1️⃣";
pub const EMOJI_SUNDAY: &str = "2️⃣";
pub const EMOJI_EARLIER: &str = "⬅️";
pub const EMOJI_LATER: &str = "➡️";

pub const ALL_REACTION_EMOJIS: [&str; 5] = [
    EMOJI_CANCEL,
    EMOJI_SATURDAY,
    EMOJI_SUNDAY,
    EMOJI_EARLIER,
    EMOJI_LATER,
];

const DAY_NAMES: [&str; 7] = [
    "понедельник",
    "вторник",
    "среда",
    "четверг",
    "пятница",
    "суббота",
    "воскресенье",
];

/// Приводит эмодзи из события Discord к каноническому виду.
pub fn normalize_emoji(raw: &str) -> Option<&'static str> {
    if raw.contains('❌') {
        Some(EMOJI_CANCEL)
    } else if raw.contains('1') && raw.contains('\u{20E3}') {
        Some(EMOJI_SATURDAY)
    } else if raw.contains('2') && raw.contains('\u{20E3}') {
        Some(EMOJI_SUNDAY)
    } else if raw.contains('⬅') {
        Some(EMOJI_EARLIER)
    } else if raw.contains('➡') {
        Some(EMOJI_LATER)
    } else {
        None
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReactionCounts {
    pub cancel: u32,
    pub saturday: u32,
    pub saturday_reached_at: Option<String>,
    pub sunday: u32,
    pub sunday_reached_at: Option<String>,
    pub earlier: u32,
    pub earlier_reached_at: Option<String>,
    pub later: u32,
    pub later_reached_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesiredSchedule {
    Cancel,
    Start(DateTime<Utc>),
}

pub fn parse_hhmm(value: &str) -> Option<NaiveTime> {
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
    NaiveTime::from_hms_opt(hours, minutes, 0)
}

fn local_to_utc(tz: Tz, date: NaiveDate, time: NaiveTime) -> Option<DateTime<Utc>> {
    let naive = date.and_time(time);
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(dt) => Some(dt.with_timezone(&Utc)),
        LocalResult::Ambiguous(first, second) => Some(first.min(second).with_timezone(&Utc)),
        LocalResult::None => None,
    }
}

pub fn parse_utc(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

pub fn format_utc(dt: DateTime<Utc>) -> String {
    dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub fn day_name_ru(day: u8) -> &'static str {
    DAY_NAMES
        .get(day.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("неизвестно")
}

pub fn format_local_datetime(settings: &GuildSettings, utc: DateTime<Utc>) -> String {
    match settings.timezone.parse::<Tz>() {
        Ok(tz) => {
            let local = utc.with_timezone(&tz);
            format!(
                "{} {:02}.{:02}.{} в {:02}:{:02} ({})",
                day_name_ru(local.weekday().number_from_monday() as u8),
                local.day(),
                local.month(),
                local.year(),
                local.hour(),
                local.minute(),
                settings.timezone
            )
        }
        Err(_) => utc.format("%Y-%m-%d %H:%M UTC").to_string(),
    }
}

/// Ближайший прошедший (или текущий) момент публикации анонса для гильдии.
pub fn latest_announcement_occurrence(
    settings: &GuildSettings,
    now_utc: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    let tz: Tz = settings.timezone.parse().ok()?;
    let announce_time = parse_hhmm(&settings.announce_time)?;
    let target_weekday = settings.announce_day.clamp(1, 7);
    let now_local = now_utc.with_timezone(&tz);
    let today = now_local.date_naive();

    for days_back in 0..=7 {
        let date = today - Duration::days(days_back);
        if date.weekday().number_from_monday() as u8 != target_weekday {
            continue;
        }
        let Some(candidate) = local_to_utc(tz, date, announce_time) else {
            continue;
        };
        if candidate.with_timezone(&tz) <= now_local {
            return Some(candidate);
        }
    }
    None
}

/// Базовое время события Discord для конкретной даты публикации анонса.
pub fn event_start_for_occurrence(
    settings: &GuildSettings,
    occurrence_utc: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    let tz: Tz = settings.timezone.parse().ok()?;
    let event_time = parse_hhmm(&settings.event_time)?;
    let occ_local = occurrence_utc.with_timezone(&tz);
    let delta_days = (settings.event_day.clamp(1, 7) as i64
        - settings.announce_day.clamp(1, 7) as i64)
        .rem_euclid(7);
    let date = occ_local.date_naive() + Duration::days(delta_days);
    let mut event_utc = local_to_utc(tz, date, event_time)?;
    if event_utc <= occurrence_utc {
        // Если событие в тот же день и не позже анонса — переносим на следующую неделю.
        event_utc = local_to_utc(tz, date + Duration::days(7), event_time)?;
    }
    Some(event_utc)
}

/// Ближайшее будущее время события по настройкам гильдии, но не раньше
/// `now_utc + min_lead`. Используется для тестового анонса, чтобы у администратора
/// было время проверить реакции до старта события.
pub fn next_event_start(
    settings: &GuildSettings,
    now_utc: DateTime<Utc>,
    min_lead: Duration,
) -> Option<DateTime<Utc>> {
    let tz: Tz = settings.timezone.parse().ok()?;
    let event_time = parse_hhmm(&settings.event_time)?;
    let target_weekday = settings.event_day.clamp(1, 7);
    let now_local = now_utc.with_timezone(&tz);
    let min_start = now_utc + min_lead;

    for offset in 0..=21 {
        let date = now_local.date_naive() + Duration::days(offset);
        if date.weekday().number_from_monday() as u8 != target_weekday {
            continue;
        }
        let Some(candidate) = local_to_utc(tz, date, event_time) else {
            continue;
        };
        if candidate >= min_start {
            return Some(candidate);
        }
    }
    None
}

fn weekend_saturday(base_date: NaiveDate) -> NaiveDate {
    let weekday = base_date.weekday().number_from_monday() as i64;
    if weekday == 7 {
        base_date - Duration::days(1)
    } else {
        base_date + Duration::days(6 - weekday)
    }
}

fn earlier_reached_first(a: &Option<String>, b: &Option<String>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a <= b,
        (None, None) => true,
        (Some(_), None) => true,
        (None, Some(_)) => false,
    }
}

/// Пересчитывает итоговое расписание по текущим реакциям.
/// Приоритеты: ❌ > день (1️⃣/2️⃣) > час (⬅️/➡️).
pub fn compute_desired_schedule(
    settings: &GuildSettings,
    base_start_utc: DateTime<Utc>,
    counts: &ReactionCounts,
) -> DesiredSchedule {
    let threshold = settings.reaction_threshold.max(1);
    if counts.cancel >= threshold {
        return DesiredSchedule::Cancel;
    }

    let Ok(tz) = settings.timezone.parse::<Tz>() else {
        return DesiredSchedule::Start(base_start_utc);
    };
    let base_local = base_start_utc.with_timezone(&tz);

    let saturday_reached = counts.saturday >= threshold;
    let sunday_reached = counts.sunday >= threshold;
    let day_choice: Option<u8> = if saturday_reached && sunday_reached {
        if earlier_reached_first(&counts.saturday_reached_at, &counts.sunday_reached_at) {
            Some(6)
        } else {
            Some(7)
        }
    } else if saturday_reached {
        Some(6)
    } else if sunday_reached {
        Some(7)
    } else {
        None
    };

    let preferred_time = parse_hhmm(&settings.event_time).unwrap_or_else(|| base_local.time());
    let (day_date, day_start) = match day_choice {
        Some(day) => {
            let saturday = weekend_saturday(base_local.date_naive());
            let date = if day == 6 {
                saturday
            } else {
                saturday + Duration::days(1)
            };
            match local_to_utc(tz, date, preferred_time) {
                Some(dt) => (date, dt),
                None => (base_local.date_naive(), base_start_utc),
            }
        }
        None => (base_local.date_naive(), base_start_utc),
    };

    let earlier_reached = counts.earlier >= threshold;
    let later_reached = counts.later >= threshold;
    let shift_hours: i64 = if earlier_reached && later_reached {
        if earlier_reached_first(&counts.earlier_reached_at, &counts.later_reached_at) {
            -1
        } else {
            1
        }
    } else if earlier_reached {
        -1
    } else if later_reached {
        1
    } else {
        0
    };

    let mut result = day_start;
    if shift_hours != 0 {
        let shifted = day_start + Duration::hours(shift_hours);
        // Сдвиг не должен выводить событие за пределы выбранного дня.
        if shifted.with_timezone(&tz).date_naive() == day_date {
            result = shifted;
        }
    }

    DesiredSchedule::Start(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill_settings(mut settings: GuildSettings) -> GuildSettings {
        settings.timezone = "Europe/Moscow".to_string();
        settings.announce_day = 5;
        settings.announce_time = "18:00".to_string();
        settings.event_day = 6;
        settings.event_time = "17:00".to_string();
        settings.reaction_threshold = 3;
        settings
    }

    fn utc(value: &str) -> DateTime<Utc> {
        parse_utc(value).unwrap()
    }

    #[test]
    fn emoji_normalization_handles_variation_selectors() {
        assert_eq!(normalize_emoji("❌"), Some(EMOJI_CANCEL));
        assert_eq!(normalize_emoji("1\u{FE0F}\u{20E3}"), Some(EMOJI_SATURDAY));
        assert_eq!(normalize_emoji("1\u{20E3}"), Some(EMOJI_SATURDAY));
        assert_eq!(normalize_emoji("2️⃣"), Some(EMOJI_SUNDAY));
        assert_eq!(normalize_emoji("⬅"), Some(EMOJI_EARLIER));
        assert_eq!(normalize_emoji("➡️"), Some(EMOJI_LATER));
        assert_eq!(normalize_emoji("👍"), None);
    }

    #[test]
    fn latest_occurrence_uses_guild_timezone() {
        let settings = fill_settings(GuildSettings::defaults(1));
        // Пятница 18:05 МСК = 15:05 UTC.
        let now = utc("2026-12-25T15:05:00Z");
        let occurrence = latest_announcement_occurrence(&settings, now).unwrap();
        assert_eq!(format_utc(occurrence), "2026-12-25T15:00:00Z");

        // До 18:00 МСК в пятницу — берём прошлую пятницу.
        let now = utc("2026-12-25T14:59:59Z");
        let occurrence = latest_announcement_occurrence(&settings, now).unwrap();
        assert_eq!(format_utc(occurrence), "2026-12-18T15:00:00Z");
    }

    #[test]
    fn event_start_is_saturday_after_friday_announcement() {
        let settings = fill_settings(GuildSettings::defaults(1));
        let occurrence = utc("2026-12-25T15:00:00Z"); // пятница 18:00 МСК
        let event = event_start_for_occurrence(&settings, occurrence).unwrap();
        assert_eq!(format_utc(event), "2026-12-26T14:00:00Z"); // суббота 17:00 МСК
    }

    #[test]
    fn cancellation_has_highest_priority() {
        let mut settings = fill_settings(GuildSettings::defaults(1));
        settings.event_day = 6;
        let base = utc("2026-12-26T14:00:00Z");
        let counts = ReactionCounts {
            cancel: 3,
            saturday: 5,
            sunday: 5,
            earlier: 5,
            later: 5,
            ..Default::default()
        };
        assert_eq!(
            compute_desired_schedule(&settings, base, &counts),
            DesiredSchedule::Cancel
        );
    }

    #[test]
    fn day_and_hour_shift_combine() {
        let settings = fill_settings(GuildSettings::defaults(1));
        let base = utc("2026-12-26T14:00:00Z"); // суббота 17:00 МСК
        let counts = ReactionCounts {
            sunday: 3,
            sunday_reached_at: Some("2026-12-25T15:01:00Z".to_string()),
            later: 3,
            later_reached_at: Some("2026-12-25T15:02:00Z".to_string()),
            ..Default::default()
        };
        assert_eq!(
            compute_desired_schedule(&settings, base, &counts),
            DesiredSchedule::Start(utc("2026-12-27T15:00:00Z")) // воскресенье 18:00 МСК
        );
    }

    #[test]
    fn day_tie_prefers_saturday() {
        let settings = fill_settings(GuildSettings::defaults(1));
        let base = utc("2026-12-26T14:00:00Z");
        let counts = ReactionCounts {
            saturday: 3,
            saturday_reached_at: Some("2026-12-25T15:01:00Z".to_string()),
            sunday: 3,
            sunday_reached_at: Some("2026-12-25T15:01:00Z".to_string()),
            ..Default::default()
        };
        assert_eq!(
            compute_desired_schedule(&settings, base, &counts),
            DesiredSchedule::Start(base)
        );
    }

    #[test]
    fn earlier_threshold_wins_among_day_reactions() {
        let settings = fill_settings(GuildSettings::defaults(1));
        let base = utc("2026-12-26T14:00:00Z");
        let counts = ReactionCounts {
            saturday: 3,
            saturday_reached_at: Some("2026-12-25T15:05:00Z".to_string()),
            sunday: 3,
            sunday_reached_at: Some("2026-12-25T15:01:00Z".to_string()),
            ..Default::default()
        };
        assert_eq!(
            compute_desired_schedule(&settings, base, &counts),
            DesiredSchedule::Start(utc("2026-12-27T14:00:00Z"))
        );
    }

    #[test]
    fn shift_does_not_cross_day_boundary() {
        let mut settings = fill_settings(GuildSettings::defaults(1));
        settings.event_time = "00:00".to_string();
        let base = utc("2026-12-25T21:00:00Z"); // суббота 00:00 МСК
        let counts = ReactionCounts {
            earlier: 3,
            earlier_reached_at: Some("2026-12-25T10:00:00Z".to_string()),
            ..Default::default()
        };
        // Сдвиг на час раньше попал бы в пятницу — остаёмся в субботу 00:00.
        assert_eq!(
            compute_desired_schedule(&settings, base, &counts),
            DesiredSchedule::Start(base)
        );

        let counts = ReactionCounts {
            later: 3,
            later_reached_at: Some("2026-12-25T10:00:00Z".to_string()),
            ..Default::default()
        };
        assert_eq!(
            compute_desired_schedule(&settings, base, &counts),
            DesiredSchedule::Start(utc("2026-12-25T22:00:00Z"))
        );
    }

    #[test]
    fn hour_tie_prefers_earlier_and_earliest_threshold_wins() {
        let settings = fill_settings(GuildSettings::defaults(1));
        let base = utc("2026-12-26T14:00:00Z");

        let tie = ReactionCounts {
            earlier: 3,
            earlier_reached_at: Some("2026-12-25T15:00:00Z".to_string()),
            later: 3,
            later_reached_at: Some("2026-12-25T15:00:00Z".to_string()),
            ..Default::default()
        };
        assert_eq!(
            compute_desired_schedule(&settings, base, &tie),
            DesiredSchedule::Start(utc("2026-12-26T13:00:00Z"))
        );

        let later_first = ReactionCounts {
            earlier: 3,
            earlier_reached_at: Some("2026-12-25T15:05:00Z".to_string()),
            later: 3,
            later_reached_at: Some("2026-12-25T15:01:00Z".to_string()),
            ..Default::default()
        };
        assert_eq!(
            compute_desired_schedule(&settings, base, &later_first),
            DesiredSchedule::Start(utc("2026-12-26T15:00:00Z"))
        );
    }

    #[test]
    fn dst_transition_uses_correct_utc_offset() {
        let mut settings = fill_settings(GuildSettings::defaults(1));
        settings.timezone = "Europe/Berlin".to_string();
        settings.announce_day = 5;
        settings.announce_time = "18:00".to_string();
        settings.event_day = 7;
        settings.event_time = "17:00".to_string();

        // Пятница 27.03.2026 18:00 CET = 17:00 UTC; воскресенье 29.03 уже CEST (UTC+2).
        let occurrence = utc("2026-03-27T17:00:00Z");
        let event = event_start_for_occurrence(&settings, occurrence).unwrap();
        assert_eq!(format_utc(event), "2026-03-29T15:00:00Z");

        // Осенью 25.10.2026 Берлин возвращается на CET (UTC+1).
        let occurrence = utc("2026-10-23T16:00:00Z");
        let event = event_start_for_occurrence(&settings, occurrence).unwrap();
        assert_eq!(format_utc(event), "2026-10-25T16:00:00Z");
    }

    #[test]
    fn below_threshold_keeps_base_schedule() {
        let settings = fill_settings(GuildSettings::defaults(1));
        let base = utc("2026-12-26T14:00:00Z");
        let counts = ReactionCounts {
            saturday: 2,
            sunday: 2,
            earlier: 2,
            later: 2,
            cancel: 2,
            ..Default::default()
        };
        assert_eq!(
            compute_desired_schedule(&settings, base, &counts),
            DesiredSchedule::Start(base)
        );
    }

    #[test]
    fn next_event_start_skips_past_and_too_soon_occurrences() {
        let settings = fill_settings(GuildSettings::defaults(1)); // событие сб 17:00 МСК
        let lead = Duration::hours(2);

        // Среда -> ближайшая суббота 17:00 МСК.
        let wednesday = utc("2026-12-23T10:00:00Z");
        assert_eq!(
            format_utc(next_event_start(&settings, wednesday, lead).unwrap()),
            "2026-12-26T14:00:00Z"
        );

        // Суббота 16:30 МСК: до старта меньше 2 часов -> следующая суббота.
        let too_soon = utc("2026-12-26T13:30:00Z");
        assert_eq!(
            format_utc(next_event_start(&settings, too_soon, lead).unwrap()),
            "2027-01-02T14:00:00Z"
        );

        // Суббота 14:30 МСК: до старта 2.5 часа -> текущая суббота подходит.
        let enough_lead = utc("2026-12-26T11:30:00Z");
        assert_eq!(
            format_utc(next_event_start(&settings, enough_lead, lead).unwrap()),
            "2026-12-26T14:00:00Z"
        );

        let mut broken = settings;
        broken.timezone = "Invalid/Zone".to_string();
        assert!(next_event_start(&broken, wednesday, lead).is_none());
    }
}
