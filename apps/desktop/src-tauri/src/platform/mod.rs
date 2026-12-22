use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::error::AppError;
use crate::models::{AppEntry, SystemCommandKind};

#[cfg(target_os = "windows")]
pub mod windows;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(any(target_os = "linux", test))]
pub mod linux_runtime;

pub trait PlatformAdapter: Send + Sync {
    fn scan_system_apps(&self, icon_cache_dir: &Path) -> Result<Vec<AppEntry>, AppError>;
    fn scan_custom_directory(&self, dir: &Path, icon_cache_dir: &Path) -> Result<Vec<AppEntry>, AppError>;
    fn launch_app(
        &self,
        exec_path: &str,
        args: Option<&str>,
        working_dir: Option<&str>,
    ) -> Result<(), AppError>;
    fn execute_system_command(&self, cmd: SystemCommandKind) -> Result<(), AppError>;
    fn extract_icon_to_png(&self, target_path: &Path, icon_cache_dir: &Path) -> Option<String>;
    /// Cheap metadata-only fingerprint of app installation directories and custom scan folders.
    fn app_sources_fingerprint(&self, custom_dirs: &[PathBuf]) -> String;
}

pub fn create_platform_adapter() -> Box<dyn PlatformAdapter> {
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsAdapter)
    }
    #[cfg(target_os = "macos")]
    {
        Box::new(macos::MacOsAdapter)
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::LinuxAdapter)
    }
}

/// Returns the display session type on Linux ("wayland" or "x11"), or None on Windows/macOS.
pub fn detect_session_type() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        if std::env::var("XDG_SESSION_TYPE")
            .map(|v| v.eq_ignore_ascii_case("wayland"))
            .unwrap_or(false)
            || std::env::var_os("WAYLAND_DISPLAY").is_some()
        {
            return Some("wayland".to_string());
        }
        if std::env::var("XDG_SESSION_TYPE")
            .map(|v| v.eq_ignore_ascii_case("x11"))
            .unwrap_or(false)
            || std::env::var_os("DISPLAY").is_some()
        {
            return Some("x11".to_string());
        }
        None
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Whether `tauri-plugin-global-shortcut` works natively in the current session.
/// On Linux Wayland, global shortcut grabbing is blocked by compositor security policy.
pub fn is_global_shortcut_supported() -> bool {
    detect_session_type().as_deref() != Some("wayland")
}

/// Returns the detected user-space runtime prefix on Linux (e.g. `~/runtime` when installed
/// via `apt-local`), or None on system installs / Windows / macOS.
pub fn detect_runtime_prefix() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        linux::detect_self_runtime_prefix().map(|p| p.to_string_lossy().to_string())
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Parse a command-line argument string respecting single/double quotes and backslash escapes.
#[allow(dead_code)]
pub fn split_shell_args(input: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        match (quote, ch) {
            (None, '"') | (None, '\'') => {
                quote = Some(ch);
            }
            (Some(q), c) if c == q => {
                quote = None;
            }
            (Some('"'), '\\') | (None, '\\') => {
                if let Some(&next) = chars.peek() {
                    if next == '"' || next == '\\' || next == ' ' || (quote.is_none() && next == '\'') {
                        current.push(chars.next().unwrap());
                    } else {
                        current.push('\\');
                    }
                } else {
                    current.push('\\');
                }
            }
            (None, c) if c.is_whitespace() => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            (_, c) => current.push(c),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

pub fn make_entry_id(prefix: &str, unique: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(prefix.as_bytes());
    hasher.update(b":");
    hasher.update(unique.to_lowercase().as_bytes());
    let hash = hex::encode(hasher.finalize());
    format!("{prefix}_{}", &hash[..16])
}

pub fn file_fingerprint_token(path: &Path) -> String {
    let (mtime_ms, len) = std::fs::metadata(path)
        .ok()
        .map(|m| {
            let ms = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis())
                .unwrap_or(0);
            (ms, m.len())
        })
        .unwrap_or((0, 0));
    format!("{}|{mtime_ms}|{len}", path.to_string_lossy())
}

pub fn hash_fingerprint_tokens(mut tokens: Vec<String>) -> String {
    use sha2::{Digest, Sha256};
    tokens.sort_unstable();
    let mut hasher = Sha256::new();
    for token in tokens {
        hasher.update(token.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_shell_args_with_quotes_and_escapes() {
        assert_eq!(
            split_shell_args(r#"--flag "hello world" 'single arg' foo\ bar"#),
            vec!["--flag", "hello world", "single arg", "foo bar"]
        );
    }
}
