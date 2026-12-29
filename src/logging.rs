//! Console logging with UTC timestamps and English messages.
//!
//! This is the clean post-holiday rollback build: every log line keeps an
//! RFC 3339 UTC timestamp and English text, without New Year jokes or banners.

use chrono::{DateTime, Utc};
use std::fmt::Arguments;

/// Formats a single clean log line with an RFC 3339 UTC timestamp.
pub fn format_line_at(now: DateTime<Utc>, level: &str, message: &str) -> String {
    let timestamp = now.format("%Y-%m-%dT%H:%M:%SZ");
    format!("[{timestamp}] [{level}] {message}")
}

pub fn format_line(level: &str, message: &str) -> String {
    format_line_at(Utc::now(), level, message)
}

fn emit(level: &str, message: &str, to_stderr: bool) {
    let line = format_line(level, message);
    if to_stderr {
        eprintln!("{line}");
    } else {
        println!("{line}");
    }
}

pub fn info(args: Arguments<'_>) {
    emit("INFO", &args.to_string(), false);
}

pub fn error(args: Arguments<'_>) {
    emit("ERROR", &args.to_string(), true);
}

/// Installs a panic hook that writes a timestamped English panic line.
/// The default hook is intentionally replaced so every console line stays timestamped.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|panic_info| {
        let payload = if let Some(text) = panic_info.payload().downcast_ref::<&str>() {
            *text
        } else if let Some(text) = panic_info.payload().downcast_ref::<String>() {
            text.as_str()
        } else {
            "unknown panic payload"
        };
        let location = panic_info
            .location()
            .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        let message = format_panic_message(payload, &location);
        emit("PANIC", &message, true);
    }));
}

/// Formats the panic message part before the logger adds the timestamp and level.
pub fn format_panic_message(payload: &str, location: &str) -> String {
    format!("PANIC at {location}: {payload}")
}

#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => {
        $crate::logging::info(format_args!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => {
        $crate::logging::error(format_args!($($arg)*))
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn log_lines_include_utc_timestamp_and_level() {
        let now = Utc.with_ymd_and_hms(2026, 12, 29, 15, 40, 12).unwrap();
        let line = format_line_at(now, "ERROR", "Scheduler: failed to read settings");
        assert_eq!(
            line,
            "[2026-12-29T15:40:12Z] [ERROR] Scheduler: failed to read settings"
        );
    }

    #[test]
    fn every_log_line_has_a_timestamp_without_holiday_jokes() {
        let line = format_line("INFO", "test message");
        assert!(line.starts_with('['));
        assert!(line.contains("Z] [INFO] test message"));
        assert!(!line.contains("New Year joke"));
    }

    #[test]
    fn panic_message_contains_location_and_payload() {
        let message = format_panic_message("boom", "src/main.rs:10:5");
        assert_eq!(message, "PANIC at src/main.rs:10:5: boom");
    }
}
