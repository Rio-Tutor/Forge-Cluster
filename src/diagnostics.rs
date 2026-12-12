use std::sync::OnceLock;

/// Severity levels ordered from most to least severe, so
/// `level <= max_level()` means "enabled".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum LogLevel {
    Error = 1,
    Warn = 2,
    Info = 3,
    Debug = 4,
}

fn max_level() -> LogLevel {
    static LEVEL: OnceLock<LogLevel> = OnceLock::new();
    *LEVEL.get_or_init(|| match std::env::var("FORGE_LOG") {
        Ok(value) => match value.trim().to_ascii_lowercase().as_str() {
            "error" => LogLevel::Error,
            "warn" | "warning" => LogLevel::Warn,
            "debug" => LogLevel::Debug,
            _ => LogLevel::Info,
        },
        Err(_) => LogLevel::Info,
    })
}

/// Emit a diagnostic to stderr if `level` is enabled by `FORGE_LOG`
/// (default: `info`). This is for operational diagnostics only; the
/// master console's user-facing output still uses stdout.
pub fn log(level: LogLevel, message: String) {
    if level <= max_level() {
        eprintln!("[FORGE {:?}] {}", level, message);
    }
}

#[macro_export]
macro_rules! forge_error {
    ($($arg:tt)*) => {
        $crate::diagnostics::log($crate::diagnostics::LogLevel::Error, format!($($arg)*))
    };
}

#[macro_export]
macro_rules! forge_warn {
    ($($arg:tt)*) => {
        $crate::diagnostics::log($crate::diagnostics::LogLevel::Warn, format!($($arg)*))
    };
}

#[macro_export]
macro_rules! forge_info {
    ($($arg:tt)*) => {
        $crate::diagnostics::log($crate::diagnostics::LogLevel::Info, format!($($arg)*))
    };
}

#[macro_export]
macro_rules! forge_debug {
    ($($arg:tt)*) => {
        $crate::diagnostics::log($crate::diagnostics::LogLevel::Debug, format!($($arg)*))
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn severity_ordering_is_error_first() {
        assert!(LogLevel::Error < LogLevel::Warn);
        assert!(LogLevel::Warn < LogLevel::Info);
        assert!(LogLevel::Info < LogLevel::Debug);
    }
}
