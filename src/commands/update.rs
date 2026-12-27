use crate::permissions::has_manage_permissions;
use serenity::all::{
    CommandInteraction, Context, CreateCommand, EditInteractionResponse, Permissions,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_UPDATE_SIZE: u64 = 200 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
/// Имя файла-кандидата в UPDATE_DIR, который забирает хост-скрипт обновления.
pub const STAGED_FILE_NAME: &str = "discord_bot_rust.new";

pub fn register() -> CreateCommand {
    CreateCommand::new("update")
        .description("Скачать обновление в папку для хост-скрипта (бот сам себя не заменяет)")
        .default_member_permissions(Permissions::MANAGE_GUILD)
        .dm_permission(false)
}

fn parse_admin_ids(raw: &str) -> Vec<u64> {
    raw.split(|ch: char| ch == ',' || ch == ';' || ch.is_whitespace())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse::<u64>().ok())
        .collect()
}

fn allowed_admin_ids() -> Vec<u64> {
    match std::env::var("UPDATE_ADMIN_IDS") {
        Ok(raw) => parse_admin_ids(&raw),
        Err(_) => Vec::new(),
    }
}

fn validate_update_url(url: &str) -> Result<(), String> {
    if url.starts_with("https://") || url.starts_with("http://") {
        Ok(())
    } else {
        Err("Update URL must start with `https://` or `http://`.".to_string())
    }
}

fn update_url() -> Result<String, String> {
    let raw = std::env::var("UPDATE_URL")
        .map_err(|_| "UPDATE_URL is not set in the container/service environment.".to_string())?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("UPDATE_URL is empty.".to_string());
    }
    validate_update_url(trimmed)?;
    Ok(trimmed.to_string())
}

fn staging_dir() -> Result<PathBuf, String> {
    let raw = std::env::var("UPDATE_DIR").map_err(|_| {
        "UPDATE_DIR is not set: mount an updates directory into the container.".to_string()
    })?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("UPDATE_DIR is empty.".to_string());
    }
    let dir = PathBuf::from(trimmed);
    if !dir.is_dir() {
        return Err(format!(
            "UPDATE_DIR `{}` does not exist or is not a directory.",
            dir.display()
        ));
    }
    Ok(dir)
}

fn staged_path(dir: &Path) -> PathBuf {
    dir.join(STAGED_FILE_NAME)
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

async fn download_update(url: &str) -> Result<Vec<u8>, String> {
    validate_update_url(url)?;
    let client = reqwest::Client::builder()
        .timeout(DOWNLOAD_TIMEOUT)
        .user_agent("discord-server-organizer-updater")
        .build()
        .map_err(|err| format!("failed to create HTTP client: {err}"))?;

    let response = client
        .get(url)
        .send()
        .await
        .map_err(|err| format!("failed to download update: {err}"))?;
    if !response.status().is_success() {
        return Err(format!("update server returned HTTP {}", response.status()));
    }
    if let Some(length) = response.content_length() {
        if length > MAX_UPDATE_SIZE {
            return Err(format!(
                "update file is too large: {} bytes (limit {})",
                length, MAX_UPDATE_SIZE
            ));
        }
    }

    let bytes = response
        .bytes()
        .await
        .map_err(|err| format!("failed to read update file: {err}"))?;
    if bytes.is_empty() {
        return Err("server returned an empty file.".to_string());
    }
    if bytes.len() as u64 > MAX_UPDATE_SIZE {
        return Err(format!(
            "update file is too large: {} bytes (limit {})",
            bytes.len(),
            MAX_UPDATE_SIZE
        ));
    }
    if !looks_like_update_binary(&bytes) {
        return Err("downloaded file is not a Linux ELF executable.".to_string());
    }
    Ok(bytes.to_vec())
}

/// Атомарно кладёт скачанный бинарник-кандидат в `UPDATE_DIR`.
/// Текущий исполняемый файл бота не изменяется.
fn stage_update(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| format!("invalid update path: {}", path.display()))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(STAGED_FILE_NAME);
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temp_path = parent.join(format!(
        ".{file_name}.stage-{}-{timestamp}.tmp",
        std::process::id()
    ));

    std::fs::write(&temp_path, bytes).map_err(|err| {
        format!(
            "failed to write temporary file {}: {err}",
            temp_path.display()
        )
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) =
            std::fs::set_permissions(&temp_path, std::fs::Permissions::from_mode(0o755))
        {
            let _ = std::fs::remove_file(&temp_path);
            return Err(format!(
                "failed to set executable permissions on update file: {err}"
            ));
        }
    }

    if let Err(err) = std::fs::rename(&temp_path, path) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(format!(
            "failed to save update file {}: {err}",
            path.display()
        ));
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum StageOutcome {
    UpToDate,
    AlreadyStaged(PathBuf),
    Staged { path: PathBuf, size: usize },
}

async fn stage_latest_update() -> Result<StageOutcome, String> {
    let url = update_url()?;
    let dir = staging_dir()?;
    let target = staged_path(&dir);
    let bytes = download_update(&url).await?;

    if let Ok(current) = std::env::current_exe().and_then(std::fs::read) {
        if current == bytes {
            return Ok(StageOutcome::UpToDate);
        }
    }
    if let Ok(existing) = std::fs::read(&target) {
        if existing == bytes {
            return Ok(StageOutcome::AlreadyStaged(target));
        }
    }

    stage_update(&target, &bytes)?;
    Ok(StageOutcome::Staged {
        path: target,
        size: bytes.len(),
    })
}

async fn respond_ephemeral(ctx: &Context, interaction: &CommandInteraction, text: &str) {
    let response = EditInteractionResponse::new().content(text);
    if let Err(err) = interaction.edit_response(&ctx.http, response).await {
        eprintln!("Failed to respond to /update: {err:?}");
    }
}

pub async fn run(ctx: &Context, interaction: &CommandInteraction) {
    // Сразу откладываем ответ: скачивание файла может занять больше 3 секунд.
    if let Err(err) = interaction.defer_ephemeral(&ctx.http).await {
        eprintln!("Failed to defer /update response: {err:?}");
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

    let admins = allowed_admin_ids();
    if admins.is_empty() {
        respond_ephemeral(
            ctx,
            interaction,
            "❌ Команда `/update` отключена. Хост должен задать `UPDATE_ADMIN_IDS` со списком Discord ID доверенных администраторов.",
        )
        .await;
        return;
    }
    if !admins.contains(&interaction.user.id.get()) {
        respond_ephemeral(
            ctx,
            interaction,
            "❌ Команда `/update` доступна только Discord-пользователям из `UPDATE_ADMIN_IDS`.",
        )
        .await;
        return;
    }

    match stage_latest_update().await {
        Ok(StageOutcome::UpToDate) => {
            respond_ephemeral(
                ctx,
                interaction,
                "✅ Установленный бинарник уже совпадает с файлом по `UPDATE_URL`; обновление не требуется.",
            )
            .await;
        }
        Ok(StageOutcome::AlreadyStaged(path)) => {
            respond_ephemeral(
                ctx,
                interaction,
                &format!(
                    "⏳ Обновление уже лежит в `{}` и ожидает обработки хост-скриптом. Бот сам себя не заменяет и не перезапускает.",
                    path.display()
                ),
            )
            .await;
        }
        Ok(StageOutcome::Staged { path, size }) => {
            let size_mb = size as f64 / (1024.0 * 1024.0);
            println!(
                "Update downloaded and staged successfully: {size_mb:.1} MB -> {}",
                path.display()
            );
            respond_ephemeral(
                ctx,
                interaction,
                &format!(
                    "✅ Обновление скачано ({size_mb:.1} МБ) и сохранено в `{}`.\n\
Бот не заменяет свой бинарник и не перезапускает контейнер: файл должен проверить и применить хост-скрипт обновления.",
                    path.display()
                ),
            )
            .await;
        }
        Err(err) => {
            eprintln!("Failed to prepare update: {err}");
            respond_ephemeral(
                ctx,
                interaction,
                &format!("❌ Не удалось скачать обновление: {err}"),
            )
            .await;
        }
    }
}

/// Проверяет обновление и при отличии от текущего/уже подготовленного файла
/// складывает кандидата в `UPDATE_DIR`. Ничего не заменяет и не завершает процесс.
async fn auto_update_check() -> Result<StageOutcome, String> {
    stage_latest_update().await
}

/// Запускает фоновую подготовку обновлений, если задан `UPDATE_INTERVAL_MINUTES > 0`.
pub fn spawn_auto_update() {
    let Ok(raw) = std::env::var("UPDATE_INTERVAL_MINUTES") else {
        return;
    };
    let Ok(minutes) = raw.trim().parse::<u64>() else {
        eprintln!(
            "UPDATE_INTERVAL_MINUTES must be an integer number of minutes; auto-update disabled."
        );
        return;
    };
    if minutes == 0 {
        return;
    }
    println!("Automatic update staging enabled: checking every {minutes} min.");
    tokio::spawn(async move {
        // Небольшая задержка после старта, чтобы бот успел подключиться к Discord.
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            match auto_update_check().await {
                Ok(StageOutcome::Staged { path, size }) => {
                    let size_mb = size as f64 / (1024.0 * 1024.0);
                    println!(
                        "Auto-update: update downloaded and staged successfully: {size_mb:.1} MB -> {}",
                        path.display()
                    );
                }
                Ok(StageOutcome::AlreadyStaged(_)) | Ok(StageOutcome::UpToDate) => {}
                Err(err) => eprintln!("Auto-update: staging error: {err}"),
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

    fn temp_dir(label: &str) -> PathBuf {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "discord_bot_update_test_{label}_{}_{}",
            std::process::id(),
            counter
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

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
    fn admin_ids_parser_accepts_commas_semicolons_and_spaces() {
        assert_eq!(
            parse_admin_ids("111, 222;333 444"),
            vec![111, 222, 333, 444]
        );
        assert!(parse_admin_ids("").is_empty());
        assert!(parse_admin_ids(" , ; ").is_empty());
    }

    #[test]
    fn stage_update_writes_candidate_without_touching_other_files() {
        let dir = temp_dir("stage");
        let target = staged_path(&dir);
        let payload = b"\x7fELFnew-binary-payload";

        stage_update(&target, payload).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), payload);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&target).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111);
        }
        // Временных файлов после установки кандидата не осталось.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name != STAGED_FILE_NAME)
            .collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");

        // Повторная запись заменяет кандидата атомарно.
        let payload2 = b"\x7fELFnew-binary-payload-v2";
        stage_update(&target, payload2).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), payload2);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
