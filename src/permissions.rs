use serenity::all::{CommandInteraction, Context, Permissions};

/// Проверяет, есть ли у автора команды право `Manage Server` или `Administrator`.
pub fn has_manage_permissions(ctx: &Context, interaction: &CommandInteraction) -> bool {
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
