use std::collections::HashSet;
use std::ffi::{CString, OsStr};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use chrono::Utc;
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSBitmapImageRepPropertyKey, NSPasteboard, NSWindow,
    NSWindowCollectionBehavior, NSWorkspace,
};
use objc2_foundation::{NSDictionary, NSSize, NSString};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use crate::error::AppError;
use crate::models::{AppEntry, SystemCommandKind};
use crate::platform::{
    file_fingerprint_token, hash_fingerprint_tokens, make_entry_id, split_shell_args,
    PlatformAdapter,
};

pub struct MacOsAdapter;

/// Configure the launcher NSWindow so it floats cleanly over full-screen Spaces
/// without pulling the user back to another desktop or appearing in window cycling.
pub fn configure_launcher_window(win: &tauri::WebviewWindow) {
    if let Ok(ptr) = win.ns_window() {
        if !ptr.is_null() {
            unsafe {
                let ns_win = &*(ptr as *const NSWindow);
                let behavior = NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary
                    | NSWindowCollectionBehavior::IgnoresCycle;
                ns_win.setCollectionBehavior(behavior);
            }
        }
    }
}

/// Returns the current macOS general pasteboard change counter for low-cost polling.
pub fn pasteboard_change_count() -> isize {
    autoreleasepool(|_| NSPasteboard::generalPasteboard().changeCount())
}

impl PlatformAdapter for MacOsAdapter {
    fn scan_system_apps(&self, icon_cache_dir: &Path) -> Result<Vec<AppEntry>, AppError> {
        let _ = std::fs::create_dir_all(icon_cache_dir);
        let now = Utc::now().timestamp_millis();
        let mut results = Vec::new();
        let mut seen_paths: HashSet<String> = HashSet::new();
        let mut seen_names: HashSet<String> = HashSet::new();

        // Scan standard application directories (pruning recursion inside `.app` bundles)
        for dir in system_app_dirs() {
            if !dir.exists() {
                continue;
            }
            let mut it = WalkDir::new(&dir).max_depth(3).into_iter();
            while let Some(entry_res) = it.next() {
                let Ok(entry) = entry_res else {
                    continue;
                };
                let path = entry.path();
                if path.extension().and_then(OsStr::to_str) == Some("app") {
                    if let Some(app_entry) = build_app_bundle_entry(
                        self,
                        path,
                        icon_cache_dir,
                        "start_menu",
                        Some(dir.to_string_lossy().to_string()),
                        now,
                        &mut seen_paths,
                        &mut seen_names,
                    ) {
                        results.push(app_entry);
                    }
                    // Never descend into `.app/Contents/...`
                    it.skip_current_dir();
                }
            }
        }

        // Explicitly include Finder.app from CoreServices
        let finder = PathBuf::from("/System/Library/CoreServices/Finder.app");
        if finder.exists() {
            if let Some(app_entry) = build_app_bundle_entry(
                self,
                &finder,
                icon_cache_dir,
                "start_menu",
                Some("/System/Library/CoreServices".to_string()),
                now,
                &mut seen_paths,
                &mut seen_names,
            ) {
                results.push(app_entry);
            }
        }

        Ok(results)
    }

    fn scan_custom_directory(&self, dir: &Path, icon_cache_dir: &Path) -> Result<Vec<AppEntry>, AppError> {
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let _ = std::fs::create_dir_all(icon_cache_dir);
        let now = Utc::now().timestamp_millis();
        let mut results = Vec::new();
        let mut seen_paths: HashSet<String> = HashSet::new();
        let mut seen_names: HashSet<String> = HashSet::new();

        let mut it = WalkDir::new(dir).max_depth(3).into_iter();
        while let Some(entry_res) = it.next() {
            let Ok(entry) = entry_res else {
                continue;
            };
            let path = entry.path();
            let ext = path
                .extension()
                .and_then(OsStr::to_str)
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();

            if ext == "app" {
                if let Some(app_entry) = build_app_bundle_entry(
                    self,
                    path,
                    icon_cache_dir,
                    "custom_dir",
                    Some(dir.to_string_lossy().to_string()),
                    now,
                    &mut seen_paths,
                    &mut seen_names,
                ) {
                    results.push(app_entry);
                }
                it.skip_current_dir();
                continue;
            }

            if !path.is_file() {
                continue;
            }

            let is_script = matches!(ext.as_str(), "sh" | "zsh" | "command" | "scpt");
            let is_executable = std::fs::metadata(path)
                .map(|m| m.permissions().mode() & 0o111 != 0)
                .unwrap_or(false);
            if !is_script && !is_executable {
                continue;
            }

            let Some(name) = path.file_stem().and_then(OsStr::to_str) else {
                continue;
            };
            let name = name.trim();
            if name.is_empty() || name.starts_with('.') {
                continue;
            }

            let exec_path = path.to_string_lossy().to_string();
            let icon_path = self.extract_icon_to_png(path, icon_cache_dir);
            results.push(AppEntry {
                id: make_entry_id("custom", &exec_path),
                name: name.to_string(),
                keywords: ext,
                exec_path,
                target_path: None,
                args: None,
                working_dir: path.parent().map(|p| p.to_string_lossy().to_string()),
                icon_path,
                source: "custom_dir".to_string(),
                root_dir: Some(dir.to_string_lossy().to_string()),
                hidden: false,
                customized: false,
                updated_at: now,
            });
        }
        Ok(results)
    }

    fn launch_app(
        &self,
        exec_path: &str,
        args: Option<&str>,
        working_dir: Option<&str>,
    ) -> Result<(), AppError> {
        let trimmed = exec_path.trim();
        if trimmed.is_empty() {
            return Err(AppError::Platform("Empty executable path".to_string()));
        }

        let lower = trimmed.to_ascii_lowercase();
        if lower.ends_with(".app") {
            let mut cmd = Command::new("open");
            cmd.arg("-a").arg(trimmed);
            if let Some(a) = args.filter(|s| !s.trim().is_empty()) {
                cmd.arg("--args");
                for part in split_shell_args(a) {
                    cmd.arg(part);
                }
            }
            cmd.spawn()
                .map_err(|e| AppError::Platform(format!("Failed to open app '{trimmed}': {e}")))?;
            return Ok(());
        }

        if lower.ends_with(".command") {
            let mut cmd = Command::new("open");
            cmd.arg(trimmed);
            if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty()) {
                cmd.current_dir(wd);
            }
            cmd.spawn()
                .map_err(|e| AppError::Platform(format!("Failed to open command script: {e}")))?;
            return Ok(());
        }

        if lower.ends_with(".scpt") {
            let mut cmd = Command::new("osascript");
            cmd.arg(trimmed);
            if let Some(a) = args.filter(|s| !s.trim().is_empty()) {
                for part in split_shell_args(a) {
                    cmd.arg(part);
                }
            }
            if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty()) {
                cmd.current_dir(wd);
            }
            cmd.spawn()
                .map_err(|e| AppError::Platform(format!("Failed to run AppleScript: {e}")))?;
            return Ok(());
        }

        if lower.ends_with(".sh") || lower.ends_with(".zsh") {
            let shell = if lower.ends_with(".zsh") { "/bin/zsh" } else { "/bin/sh" };
            let mut cmd = Command::new(shell);
            cmd.arg(trimmed);
            if let Some(a) = args.filter(|s| !s.trim().is_empty()) {
                for part in split_shell_args(a) {
                    cmd.arg(part);
                }
            }
            if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty()) {
                cmd.current_dir(wd);
            }
            cmd.spawn()
                .map_err(|e| AppError::Platform(format!("Failed to run script '{trimmed}': {e}")))?;
            return Ok(());
        }

        let mut cmd = Command::new(trimmed);
        if let Some(a) = args.filter(|s| !s.trim().is_empty()) {
            for part in split_shell_args(a) {
                cmd.arg(part);
            }
        }
        if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty()) {
            cmd.current_dir(wd);
        }
        cmd.spawn()
            .map_err(|e| AppError::Platform(format!("Failed to launch '{trimmed}': {e}")))?;
        Ok(())
    }

    fn execute_system_command(&self, cmd: SystemCommandKind) -> Result<(), AppError> {
        match cmd {
            SystemCommandKind::Lock => {
                if lock_screen_immediate() {
                    return Ok(());
                }
                run_checked("pmset", &["displaysleepnow"], "Lock screen")
            }
            SystemCommandKind::Sleep => run_checked("pmset", &["sleepnow"], "Sleep"),
            SystemCommandKind::Restart => run_osascript(
                "tell application \"System Events\" to restart",
                "System Events",
                "Restart",
            ),
            SystemCommandKind::Shutdown => run_osascript(
                "tell application \"System Events\" to shut down",
                "System Events",
                "Shut down",
            ),
            SystemCommandKind::EmptyTrash => run_osascript(
                "tell application \"Finder\" to empty trash",
                "Finder",
                "Empty Trash",
            ),
        }
    }

    fn extract_icon_to_png(&self, target_path: &Path, icon_cache_dir: &Path) -> Option<String> {
        let path_str = target_path.to_string_lossy();
        let mut hasher = Sha256::new();
        hasher.update(path_str.as_bytes());
        let hash = hex::encode(hasher.finalize());
        let out_path = icon_cache_dir.join(format!("{}.png", &hash[..20]));
        if out_path.exists() {
            return Some(out_path.to_string_lossy().to_string());
        }

        // Primary: native AppKit NSWorkspace iconForFile (handles Assets.car, .icns, and generic file icons)
        if extract_icon_via_appkit(&path_str, &out_path) {
            return Some(out_path.to_string_lossy().to_string());
        }

        // Fallback: convert bundle `.icns` via macOS `sips`
        if target_path.extension().and_then(OsStr::to_str) == Some("app") {
            if let Some(icns_path) = resolve_bundle_icns_path(target_path) {
                let ok = Command::new("sips")
                    .args([
                        "-s",
                        "format",
                        "png",
                        "-z",
                        "128",
                        "128",
                        &icns_path.to_string_lossy(),
                        "--out",
                        &out_path.to_string_lossy(),
                    ])
                    .output()
                    .map(|o| o.status.success() && out_path.exists())
                    .unwrap_or(false);
                if ok {
                    return Some(out_path.to_string_lossy().to_string());
                }
            }
        }

        None
    }

    fn app_sources_fingerprint(&self, custom_dirs: &[PathBuf]) -> String {
        let mut tokens: Vec<String> = Vec::new();

        for dir in system_app_dirs() {
            if !dir.exists() {
                continue;
            }
            let mut it = WalkDir::new(&dir).max_depth(3).into_iter();
            while let Some(entry_res) = it.next() {
                let Ok(entry) = entry_res else {
                    continue;
                };
                let path = entry.path();
                if path.extension().and_then(OsStr::to_str) == Some("app") {
                    tokens.push(app_bundle_fingerprint_token(path));
                    it.skip_current_dir();
                }
            }
        }

        for dir in custom_dirs {
            tokens.push(format!("custom_dir:{}", dir.to_string_lossy()));
            if !dir.exists() {
                continue;
            }
            let mut it = WalkDir::new(dir).max_depth(3).into_iter();
            while let Some(entry_res) = it.next() {
                let Ok(entry) = entry_res else {
                    continue;
                };
                let path = entry.path();
                let ext = path
                    .extension()
                    .and_then(OsStr::to_str)
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                if ext == "app" {
                    tokens.push(app_bundle_fingerprint_token(path));
                    it.skip_current_dir();
                    continue;
                }
                if !path.is_file() {
                    continue;
                }
                let is_script = matches!(ext.as_str(), "sh" | "zsh" | "command" | "scpt");
                let is_executable = std::fs::metadata(path)
                    .map(|m| m.permissions().mode() & 0o111 != 0)
                    .unwrap_or(false);
                if is_script || is_executable {
                    tokens.push(file_fingerprint_token(path));
                }
            }
        }

        hash_fingerprint_tokens(tokens)
    }
}

fn system_app_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Library/CoreServices/Applications"),
    ];
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(&home).join("Applications"));
    }
    dirs
}

fn app_bundle_fingerprint_token(app_path: &Path) -> String {
    let plist_path = app_path.join("Contents/Info.plist");
    format!(
        "{}||{}",
        file_fingerprint_token(app_path),
        file_fingerprint_token(&plist_path)
    )
}

fn build_app_bundle_entry(
    adapter: &MacOsAdapter,
    path: &Path,
    icon_cache_dir: &Path,
    source: &str,
    root_dir: Option<String>,
    now: i64,
    seen_paths: &mut HashSet<String>,
    seen_names: &mut HashSet<String>,
) -> Option<AppEntry> {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let canonical_key = canonical.to_string_lossy().to_lowercase();
    if !seen_paths.insert(canonical_key) {
        return None;
    }

    let file_stem = path.file_stem().and_then(OsStr::to_str)?.trim().to_string();
    if file_stem.is_empty() {
        return None;
    }

    let meta = read_bundle_metadata(path);
    // Prefer localized Chinese display name or bundle display name, keeping English/stem as keywords
    let display_name = meta
        .localized_name
        .clone()
        .or_else(|| meta.display_name.clone())
        .unwrap_or_else(|| file_stem.clone());

    if !seen_names.insert(display_name.to_lowercase()) {
        return None;
    }

    let mut keyword_parts: Vec<String> = Vec::new();
    for candidate in [
        Some(file_stem),
        meta.display_name,
        meta.bundle_name,
        meta.localized_name,
        meta.bundle_id,
    ]
    .into_iter()
    .flatten()
    {
        let trimmed = candidate.trim();
        if !trimmed.is_empty()
            && !trimmed.eq_ignore_ascii_case(&display_name)
            && !keyword_parts.iter().any(|k| k.eq_ignore_ascii_case(trimmed))
        {
            keyword_parts.push(trimmed.to_string());
        }
    }

    let exec_path = path.to_string_lossy().to_string();
    let icon_path = adapter.extract_icon_to_png(path, icon_cache_dir);

    Some(AppEntry {
        id: make_entry_id(if source == "custom_dir" { "custom" } else { "mac" }, &exec_path),
        name: display_name,
        keywords: keyword_parts.join(" "),
        exec_path,
        target_path: None,
        args: None,
        working_dir: None,
        icon_path,
        source: source.to_string(),
        root_dir,
        hidden: false,
        customized: false,
        updated_at: now,
    })
}

#[derive(Default)]
struct BundleMetadata {
    display_name: Option<String>,
    bundle_name: Option<String>,
    localized_name: Option<String>,
    bundle_id: Option<String>,
}

fn read_bundle_metadata(app_path: &Path) -> BundleMetadata {
    let mut meta = BundleMetadata::default();
    let info_plist = app_path.join("Contents/Info.plist");
    if let Ok(plist::Value::Dictionary(dict)) = plist::Value::from_file(&info_plist) {
        meta.display_name = dict
            .get("CFBundleDisplayName")
            .and_then(|v| v.as_string())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        meta.bundle_name = dict
            .get("CFBundleName")
            .and_then(|v| v.as_string())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        meta.bundle_id = dict
            .get("CFBundleIdentifier")
            .and_then(|v| v.as_string())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
    }

    // Check localized Simplified Chinese display name so users can search both Chinese & English names
    for lproj in ["zh_CN.lproj", "zh-Hans.lproj", "zh_Hans.lproj"] {
        let strings_path = app_path.join("Contents/Resources").join(lproj).join("InfoPlist.strings");
        if strings_path.is_file() {
            if let Some(name) = read_localized_bundle_name(&strings_path) {
                meta.localized_name = Some(name);
                break;
            }
        }
    }

    meta
}

fn read_localized_bundle_name(strings_path: &Path) -> Option<String> {
    // 1. Try binary / XML plist first
    if let Ok(plist::Value::Dictionary(dict)) = plist::Value::from_file(strings_path) {
        if let Some(s) = dict
            .get("CFBundleDisplayName")
            .or_else(|| dict.get("CFBundleName"))
            .and_then(|v| v.as_string())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_string());
        }
    }

    // 2. Fallback: classic OpenStep .strings format (UTF-8 or UTF-16)
    let bytes = std::fs::read(strings_path).ok()?;
    let text = decode_strings_file(&bytes)?;
    for key in ["CFBundleDisplayName", "CFBundleName"] {
        if let Some(val) = parse_openstep_strings_key(&text, key) {
            return Some(val);
        }
    }
    None
}

fn decode_strings_file(bytes: &[u8]) -> Option<String> {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16(&u16s).ok()
    } else if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16(&u16s).ok()
    } else {
        String::from_utf8(bytes.to_vec()).ok()
    }
}

fn parse_openstep_strings_key(text: &str, key: &str) -> Option<String> {
    let quoted_key = format!("\"{key}\"");
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(after_key) = trimmed
            .strip_prefix(&quoted_key)
            .or_else(|| trimmed.strip_prefix(key))
        else {
            continue;
        };
        let Some(after_eq) = after_key.trim_start().strip_prefix('=') else {
            continue;
        };
        let Some(rest) = after_eq.trim_start().strip_prefix('"') else {
            continue;
        };
        let Some(end) = rest.find('"') else {
            continue;
        };
        let val = rest[..end].trim();
        if !val.is_empty() {
            return Some(val.to_string());
        }
    }
    None
}

fn resolve_bundle_icns_path(app_path: &Path) -> Option<PathBuf> {
    let info_plist = app_path.join("Contents/Info.plist");
    let plist::Value::Dictionary(dict) = plist::Value::from_file(&info_plist).ok()? else {
        return None;
    };
    let icon_name = dict
        .get("CFBundleIconFile")
        .or_else(|| dict.get("CFBundleIconName"))
        .and_then(|v| v.as_string())?
        .trim();
    if icon_name.is_empty() {
        return None;
    }
    let resources = app_path.join("Contents/Resources");
    let direct = resources.join(icon_name);
    if direct.is_file() {
        return Some(direct);
    }
    let with_ext = resources.join(format!("{icon_name}.icns"));
    if with_ext.is_file() {
        return Some(with_ext);
    }
    None
}

fn extract_icon_via_appkit(file_path: &str, out_path: &Path) -> bool {
    autoreleasepool(|_| {
        let ns_path = NSString::from_str(file_path);
        let workspace = NSWorkspace::sharedWorkspace();
        let icon = workspace.iconForFile(&ns_path);
        icon.setSize(NSSize::new(128.0, 128.0));

        let Some(tiff) = icon.TIFFRepresentation() else {
            return false;
        };
        let Some(rep) = NSBitmapImageRep::imageRepWithData(&tiff) else {
            return false;
        };
        let empty_props = NSDictionary::<NSBitmapImageRepPropertyKey, AnyObject>::new();
        let png_data = unsafe {
            rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &empty_props)
        };
        let Some(png_data) = png_data else {
            return false;
        };
        let bytes = png_data.to_vec();
        if bytes.is_empty() {
            return false;
        }
        std::fs::write(out_path, bytes).is_ok()
    })
}

/// Calls Apple's `SACLockScreenImmediate` dynamically to lock the screen immediately
/// without requiring Accessibility permissions. Returns false if unavailable.
fn lock_screen_immediate() -> bool {
    const LOGIN_FRAMEWORK: &str =
        "/System/Library/PrivateFrameworks/login.framework/Versions/Current/login";
    let Ok(lib_path) = CString::new(LOGIN_FRAMEWORK) else {
        return false;
    };
    let Ok(sym_name) = CString::new("SACLockScreenImmediate") else {
        return false;
    };

    unsafe {
        let handle = libc::dlopen(lib_path.as_ptr(), libc::RTLD_LAZY);
        if handle.is_null() {
            return false;
        }
        let sym = libc::dlsym(handle, sym_name.as_ptr());
        if sym.is_null() {
            libc::dlclose(handle);
            return false;
        }
        let lock_fn: extern "C" fn() = std::mem::transmute(sym);
        lock_fn();
        libc::dlclose(handle);
        true
    }
}

fn run_checked(bin: &str, args: &[&str], action: &str) -> Result<(), AppError> {
    let output = Command::new(bin)
        .args(args)
        .output()
        .map_err(|e| AppError::Platform(format!("{action} failed to invoke '{bin}': {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(AppError::Platform(if stderr.is_empty() {
            format!("{action} failed with exit status {}", output.status)
        } else {
            format!("{action} failed: {stderr}")
        }));
    }
    Ok(())
}

fn run_osascript(script: &str, target_app: &str, action: &str) -> Result<(), AppError> {
    let output = Command::new("osascript")
        .args(["-e", script])
        .output()
        .map_err(|e| AppError::Platform(format!("{action} failed to invoke osascript: {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.contains("-1743") || stderr.to_ascii_lowercase().contains("not authorized") {
            return Err(AppError::Platform(format!(
                "{action} requires macOS Automation permission for '{target_app}'. Enable xstarter in System Settings → Privacy & Security → Automation."
            )));
        }
        return Err(AppError::Platform(if stderr.is_empty() {
            format!("{action} failed with exit status {}", output.status)
        } else {
            format!("{action} failed: {stderr}")
        }));
    }
    Ok(())
}
