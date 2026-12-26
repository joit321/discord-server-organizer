use crate::permissions::has_manage_permissions;
use serenity::all::{
    CommandInteraction, CommandOptionType, Context, CreateCommand, CreateCommandOption,
    EditInteractionResponse, Permissions, ResolvedValue,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_UPDATE_SIZE: u64 = 200 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

pub fn register() -> CreateCommand {
    CreateCommand::new("update")
        .description("Скачать обновление бота и заменить бинарник (для админов)")
        .default_member_permissions(Permissions::MANAGE_GUILD)
        .dm_permission(false)
        .add_option(
            CreateCommandOption::new(
                CommandOptionType::String,
                "url",
                "URL бинарника обновления (по умолчанию из UPDATE_URL)",
            )
            .required(false),
        )
        .add_option(
            CreateCommandOption::new(
                CommandOptionType::Boolean,
                "restart",
                "Завершить процесс после замены, чтобы Docker/systemd перезапустил бота",
            )
            .required(false),
        )
}

fn string_option<'a>(interaction: &'a CommandInteraction, name: &str) -> Option<&'a str> {
    interaction
        .data
        .options()
        .into_iter()
        .find(|option| option.name == name)
        .and_then(|option| match option.value {
            ResolvedValue::String(value) => Some(value),
            _ => None,
        })
}

fn boolean_option(interaction: &CommandInteraction, name: &str) -> Option<bool> {
    interaction
        .data
        .options()
        .into_iter()
        .find(|option| option.name == name)
        .and_then(|option| match option.value {
            ResolvedValue::Boolean(value) => Some(value),
            _ => None,
        })
}

fn env_flag(name: &str) -> bool {
    match std::env::var(name) {
        Ok(raw) => matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        Err(_) => false,
    }
}

fn auto_restart_enabled() -> bool {
    env_flag("UPDATE_AUTO_RESTART")
}

fn resolve_update_url(interaction: &CommandInteraction) -> Option<String> {
    if let Some(url) = string_option(interaction, "url") {
        let trimmed = url.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let raw = std::env::var("UPDATE_URL").ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn validate_update_url(url: &str) -> Result<(), String> {
    if url.starts_with("https://") || url.starts_with("http://") {
        Ok(())
    } else {
        Err("URL обновления должен начинаться с `https://` или `http://`.".to_string())
    }
}

fn looks_like_update_binary(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        bytes.starts_with(b"\x7fELF")
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

fn update_target_path() -> Result<PathBuf, String> {
    if let Ok(custom) = std::env::var("UPDATE_TARGET_PATH") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    std::env::current_exe()
        .map_err(|err| format!("не удалось определить путь к текущему бинарнику: {err}"))
}

async fn download_update(url: &str) -> Result<Vec<u8>, String> {
    validate_update_url(url)?;
    let client = reqwest::Client::builder()
        .timeout(DOWNLOAD_TIMEOUT)
        .user_agent("discord-server-organizer-updater")
        .build()
        .map_err(|err| format!("не удалось создать HTTP-клиент: {err}"))?;

    let response = client
        .get(url)
        .send()
        .await
        .map_err(|err| format!("ошибка скачивания обновления: {err}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "сервер обновления вернул HTTP {}",
            response.status()
        ));
    }
    if let Some(length) = response.content_length() {
        if length > MAX_UPDATE_SIZE {
            return Err(format!(
                "файл обновления слишком большой: {} байт (лимит {})",
                length, MAX_UPDATE_SIZE
            ));
        }
    }

    let bytes = response
        .bytes()
        .await
        .map_err(|err| format!("ошибка чтения файла обновления: {err}"))?;
    if bytes.is_empty() {
        return Err("сервер вернул пустой файл.".to_string());
    }
    if bytes.len() as u64 > MAX_UPDATE_SIZE {
        return Err(format!(
            "файл обновления слишком большой: {} байт (лимит {})",
            bytes.len(),
            MAX_UPDATE_SIZE
        ));
    }
    if !looks_like_update_binary(&bytes) {
        return Err("скачанный файл не похож на исполняемый бинарник Linux (ELF).".to_string());
    }
    Ok(bytes.to_vec())
}

fn install_update(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| format!("некорректный путь для обновления: {}", path.display()))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("discord_bot_rust");
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temp_path = parent.join(format!(
        ".{file_name}.update-{}-{timestamp}.tmp",
        std::process::id()
    ));

    std::fs::write(&temp_path, bytes).map_err(|err| {
        format!(
            "не удалось записать временный файл {}: {err}",
            temp_path.display()
        )
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let permissions = std::fs::metadata(path)
            .map(|meta| meta.permissions())
            .unwrap_or_else(|_| std::fs::Permissions::from_mode(0o755));
        if let Err(err) = std::fs::set_permissions(&temp_path, permissions) {
            let _ = std::fs::remove_file(&temp_path);
            return Err(format!("не удалось выставить права на бинарник: {err}"));
        }
    }

    if let Err(err) = std::fs::rename(&temp_path, path) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(format!(
            "не удалось заменить бинарник {}: {err}",
            path.display()
        ));
    }
    Ok(())
}

async fn respond_ephemeral(ctx: &Context, interaction: &CommandInteraction, text: &str) {
    let response = EditInteractionResponse::new().content(text);
    if let Err(err) = interaction.edit_response(&ctx.http, response).await {
        eprintln!("Ошибка ответа на /update: {err:?}");
    }
}

pub async fn run(ctx: &Context, interaction: &CommandInteraction) {
    // Сразу откладываем ответ: скачивание файла может занять больше 3 секунд.
    if let Err(err) = interaction.defer_ephemeral(&ctx.http).await {
        eprintln!("Ошибка defer на /update: {err:?}");
        return;
    }

    if interaction.guild_id.is_none() {
        respond_ephemeral(ctx, interaction, "Команда доступна только на сервере.").await;
        return;
    }

    if !has_manage_permissions(ctx, interaction) {
        respond_ephemeral(
            ctx,
            interaction,
            "❌ Недостаточно прав. Нужно право «Управление сервером» или «Администратор».",
        )
        .await;
        return;
    }

    let Some(url) = resolve_update_url(interaction) else {
        respond_ephemeral(
            ctx,
            interaction,
            "❌ Не задан URL обновления. Укажите `UPDATE_URL` в окружении или параметр `url`.",
        )
        .await;
        return;
    };

    let bytes = match download_update(&url).await {
        Ok(bytes) => bytes,
        Err(err) => {
            eprintln!("Ошибка скачивания обновления: {err}");
            respond_ephemeral(
                ctx,
                interaction,
                &format!("❌ Не удалось скачать обновление: {err}"),
            )
            .await;
            return;
        }
    };

    let target = match update_target_path() {
        Ok(path) => path,
        Err(err) => {
            respond_ephemeral(ctx, interaction, &format!("❌ {err}")).await;
            return;
        }
    };

    if let Err(err) = install_update(&target, &bytes) {
        eprintln!("Ошибка установки обновления: {err}");
        respond_ephemeral(
            ctx,
            interaction,
            &format!("❌ Не удалось установить обновление: {err}"),
        )
        .await;
        return;
    }

    let size_mb = bytes.len() as f64 / (1024.0 * 1024.0);
    let restart = boolean_option(interaction, "restart").unwrap_or_else(auto_restart_enabled);
    let mut text = format!(
        "✅ Обновление скачано ({size_mb:.1} МБ) и установлено в `{}`.\nПерезапустите бота, чтобы запустить новую версию.",
        target.display()
    );
    if restart {
        text.push_str("\n♻️ Процесс завершится через 2 секунды — контейнер/сервис должен перезапустить новую версию.");
    }
    respond_ephemeral(ctx, interaction, &text).await;

    if restart {
        tokio::spawn(async {
            tokio::time::sleep(Duration::from_secs(2)).await;
            std::process::exit(0);
        });
    }
}

/// Проверяет обновление по `UPDATE_URL` и заменяет бинарник, только если
/// скачанный файл отличается от текущего. Возвращает `Ok(true)`, если файл обновлён.
pub async fn auto_update_check() -> Result<bool, String> {
    let raw = std::env::var("UPDATE_URL").map_err(|_| "UPDATE_URL не задан".to_string())?;
    let url = raw.trim();
    if url.is_empty() {
        return Err("UPDATE_URL пуст".to_string());
    }
    let bytes = download_update(url).await?;
    let target = update_target_path()?;
    if let Ok(current) = std::fs::read(&target) {
        if current == bytes {
            return Ok(false);
        }
    }
    install_update(&target, &bytes)?;
    Ok(true)
}

/// Запускает фоновую проверку обновлений, если задан `UPDATE_INTERVAL_MINUTES > 0`.
pub fn spawn_auto_update() {
    let Ok(raw) = std::env::var("UPDATE_INTERVAL_MINUTES") else {
        return;
    };
    let Ok(minutes) = raw.trim().parse::<u64>() else {
        eprintln!(
            "UPDATE_INTERVAL_MINUTES должно быть целым числом минут; автообновление отключено."
        );
        return;
    };
    if minutes == 0 {
        return;
    }
    println!("Автообновление включено: проверка раз в {minutes} мин.");
    tokio::spawn(async move {
        // Небольшая задержка после старта, чтобы бот успел подключиться к Discord.
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            match auto_update_check().await {
                Ok(true) => {
                    println!("Автообновление: бинарник обновлён.");
                    if auto_restart_enabled() {
                        println!("Автообновление: перезапуск процесса для запуска новой версии...");
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        std::process::exit(0);
                    }
                }
                Ok(false) => {}
                Err(err) => eprintln!("Автообновление: ошибка проверки: {err}"),
            }
            let sleep_minutes = minutes.max(1);
            tokio::time::sleep(Duration::from_secs(sleep_minutes.saturating_mul(60))).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn update_url_validation_accepts_http_and_https_only() {
        assert!(validate_update_url("https://example.com/bot").is_ok());
        assert!(validate_update_url("http://127.0.0.1:8080/bot").is_ok());
        assert!(validate_update_url("ftp://example.com/bot").is_err());
        assert!(validate_update_url("/tmp/bot").is_err());
        assert!(validate_update_url("").is_err());
    }

    #[test]
    fn update_binary_validation_rejects_empty_and_non_elf() {
        assert!(!looks_like_update_binary(b""));
        #[cfg(target_os = "linux")]
        {
            assert!(!looks_like_update_binary(b"<html>not found</html>"));
            assert!(looks_like_update_binary(b"\x7fELF\x02\x01\x01"));
        }
        #[cfg(not(target_os = "linux"))]
        assert!(looks_like_update_binary(b"binary"));
    }

    #[test]
    fn install_update_replaces_file_atomically_and_keeps_executable() {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "discord_bot_update_test_{}_{}",
            std::process::id(),
            counter
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("discord_bot_rust");
        std::fs::write(&target, b"old-binary").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let payload = b"\x7fELFnew-binary-payload";
        install_update(&target, payload).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), payload);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&target).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111);
        }
        // Временных файлов после установки не осталось.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name != "discord_bot_rust")
            .collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
