use serenity::all::GuildId;

/// Централизованная проверка тестового режима.
/// Если `GUILD_ID` задан, бот обрабатывает события только этого сервера.
pub fn is_allowed(test_guild_id: Option<GuildId>, guild_id: GuildId) -> bool {
    match test_guild_id {
        Some(allowed) => allowed == guild_id,
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_mode_allows_any_guild() {
        assert!(is_allowed(None, GuildId::new(1)));
        assert!(is_allowed(None, GuildId::new(2)));
    }

    #[test]
    fn test_mode_allows_only_selected_guild() {
        let allowed = GuildId::new(42);
        assert!(is_allowed(Some(allowed), GuildId::new(42)));
        assert!(!is_allowed(Some(allowed), GuildId::new(43)));
    }
}
