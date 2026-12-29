use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use chrono::Utc;
use image::{ImageBuffer, Rgba};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use walkdir::WalkDir;
use windows::core::{GUID, Interface, PCWSTR};
use windows::Win32::Foundation::{FILETIME, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, WIN32_FIND_DATAW};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryInfoKeyW, RegQueryValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    REG_DWORD, REG_EXPAND_SZ, REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Shell::{
    FOLDERID_CommonStartMenu, FOLDERID_Desktop, FOLDERID_PublicDesktop, FOLDERID_StartMenu,
    IShellItemImageFactory, IShellLinkW, KNOWN_FOLDER_FLAG, SHCreateItemFromParsingName,
    SHEmptyRecycleBinW, SHGetFileInfoW, SHGetKnownFolderPath, ShellExecuteW, ShellLink,
    SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHFILEINFOW, SHGFI_ICON,
    SHGFI_LARGEICON, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT, SLGP_RAWPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO, SW_SHOWNORMAL};

use crate::error::AppError;
use crate::models::{AppEntry, SystemCommandKind};
use crate::platform::{
    file_fingerprint_token, hash_fingerprint_tokens, make_entry_id, PlatformAdapter,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ICON_SIZE_PX: i32 = 64;

/// Ensures COM is initialized (STA) for Windows Shell APIs on worker threads.
struct ComGuard(bool);

impl ComGuard {
    fn init() -> Self {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            // S_OK or S_FALSE both require a matching CoUninitialize; RPC_E_CHANGED_MODE does not.
            Self(hr.is_ok())
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

pub struct WindowsAdapter;

/// Returns the current Win32 clipboard sequence number so the watcher avoids opening
/// and hashing clipboard contents every poll interval when nothing changed.
pub fn clipboard_sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

#[derive(Debug, Deserialize)]
struct StartAppItem {
    #[serde(rename = "Name")]
    name: Option<String>,
    #[serde(rename = "AppID")]
    app_id: Option<String>,
}

impl PlatformAdapter for WindowsAdapter {
    fn scan_system_apps(&self, icon_cache_dir: &Path) -> Result<Vec<AppEntry>, AppError> {
        let _com = ComGuard::init();
        let _ = std::fs::create_dir_all(icon_cache_dir);
        let now = Utc::now().timestamp_millis();
        let mut results: Vec<AppEntry> = Vec::new();
        let mut seen_names: HashSet<String> = HashSet::new();
        let mut target_index: HashMap<String, usize> = HashMap::new();

        // 1. Scan Start Menu shortcuts (All Users + Current User, including redirected Known Folders)
        for dir in start_menu_dirs() {
            if !dir.exists() {
                continue;
            }
            let root_dir_str = normalize_dir_display(&dir);
            let mut it = WalkDir::new(&dir).max_depth(5).into_iter();
            while let Some(entry_res) = it.next() {
                let Ok(entry) = entry_res else {
                    continue;
                };
                let path = entry.path();
                if entry.file_type().is_dir() {
                    if is_startup_folder(path) {
                        it.skip_current_dir();
                    }
                    continue;
                }
                if !path.is_file() {
                    continue;
                }
                scan_shortcut_file(
                    self,
                    path,
                    &root_dir_str,
                    "start_menu",
                    "start",
                    false,
                    now,
                    icon_cache_dir,
                    &mut results,
                    &mut seen_names,
                    &mut target_index,
                );
            }
        }

        // 2. Scan Desktop shortcuts & executables (Public Desktop + User/OneDrive Desktop, depth 1)
        for dir in desktop_dirs() {
            if !dir.exists() {
                continue;
            }
            let root_dir_str = normalize_dir_display(&dir);
            let Ok(read_dir) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in read_dir.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                scan_shortcut_file(
                    self,
                    &path,
                    &root_dir_str,
                    "desktop",
                    "desktop",
                    true,
                    now,
                    icon_cache_dir,
                    &mut results,
                    &mut seen_names,
                    &mut target_index,
                );
            }
        }

        // 3. Scan UWP / Microsoft Store apps via Get-StartApps (hidden console)
        if let Ok(uwp_apps) = scan_uwp_start_apps(now, icon_cache_dir, &mut seen_names, &target_index) {
            results.extend(uwp_apps);
        }

        // 4. Scan installed applications from Windows Registry (Uninstall keys)
        scan_registry_uninstall_apps(
            self,
            now,
            icon_cache_dir,
            &mut results,
            &mut seen_names,
            &mut target_index,
        );

        // 5. Scan Windows Registry App Paths (adds remaining registered EXEs & enriches keywords)
        scan_registry_app_paths(
            self,
            now,
            icon_cache_dir,
            &mut results,
            &mut seen_names,
            &mut target_index,
        );

        Ok(results)
    }

    fn scan_custom_directory(&self, dir: &Path, icon_cache_dir: &Path) -> Result<Vec<AppEntry>, AppError> {
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let _com = ComGuard::init();
        let _ = std::fs::create_dir_all(icon_cache_dir);
        let now = Utc::now().timestamp_millis();
        let root_dir_str = normalize_dir_display(dir);
        let allowed_exts = ["exe", "lnk", "bat", "cmd", "ps1"];
        let mut results = Vec::new();

        for entry in WalkDir::new(dir).max_depth(3).into_iter().flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let ext = path
                .extension()
                .and_then(OsStr::to_str)
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            if !allowed_exts.contains(&ext.as_str()) {
                continue;
            }
            let name = match path.file_stem().and_then(OsStr::to_str) {
                Some(n) if !n.trim().is_empty() => n.trim().to_string(),
                _ => continue,
            };
            let target_path = if ext == "lnk" {
                resolve_lnk_target(path)
            } else {
                None
            };
            let mut keywords = ext;
            if let Some(ref target) = target_path {
                if let Some(stem) = Path::new(target).file_stem().and_then(OsStr::to_str) {
                    append_keyword(&mut keywords, &name, stem);
                }
            }
            let exec_path = path.to_string_lossy().to_string();
            let icon_path = self.extract_icon_to_png(path, icon_cache_dir);
            results.push(AppEntry {
                id: make_entry_id("custom", &exec_path),
                name,
                keywords,
                exec_path,
                target_path,
                args: None,
                working_dir: path.parent().map(|p| p.to_string_lossy().to_string()),
                icon_path,
                source: "custom_dir".to_string(),
                root_dir: Some(root_dir_str.clone()),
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

        // UWP / AppsFolder launch
        if trimmed.starts_with("shell:AppsFolder\\") {
            Command::new("explorer.exe")
                .arg(trimmed)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .map_err(|e| AppError::Platform(format!("Failed to launch UWP app: {e}")))?;
            return Ok(());
        }

        let lower = trimmed.to_lowercase();
        if lower.ends_with(".lnk") || lower.ends_with(".url") {
            return shell_execute_open(trimmed, args, working_dir);
        }

        if lower.ends_with(".ps1") {
            let mut cmd = Command::new("powershell.exe");
            cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", trimmed]);
            if let Some(a) = args.filter(|s| !s.trim().is_empty()) {
                for part in split_args(a) {
                    cmd.arg(part);
                }
            }
            if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty()) {
                cmd.current_dir(wd);
            }
            cmd.spawn()
                .map_err(|e| AppError::Platform(format!("Failed to launch PowerShell script: {e}")))?;
            return Ok(());
        }

        if lower.ends_with(".bat") || lower.ends_with(".cmd") {
            let mut cmd = Command::new("cmd.exe");
            cmd.args(["/C", trimmed]);
            if let Some(a) = args.filter(|s| !s.trim().is_empty()) {
                for part in split_args(a) {
                    cmd.arg(part);
                }
            }
            if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty()) {
                cmd.current_dir(wd);
            }
            cmd.spawn()
                .map_err(|e| AppError::Platform(format!("Failed to launch batch script: {e}")))?;
            return Ok(());
        }

        let mut cmd = Command::new(trimmed);
        if let Some(a) = args.filter(|s| !s.trim().is_empty()) {
            for part in split_args(a) {
                cmd.arg(part);
            }
        }
        if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty()) {
            cmd.current_dir(wd);
        }
        match cmd.spawn() {
            Ok(_) => Ok(()),
            // ERROR_ELEVATION_REQUIRED (740): delegate to Windows ShellExecuteW so UAC prompt is shown
            Err(e) if e.raw_os_error() == Some(740) => {
                shell_execute_open(trimmed, args, working_dir)
            }
            Err(e) => Err(AppError::Platform(format!("Failed to launch '{trimmed}': {e}"))),
        }
    }

    fn execute_system_command(&self, cmd: SystemCommandKind) -> Result<(), AppError> {
        match cmd {
            SystemCommandKind::Lock => {
                unsafe {
                    LockWorkStation()
                        .map_err(|e| AppError::Platform(format!("LockWorkStation failed: {e}")))?;
                }
                Ok(())
            }
            SystemCommandKind::Sleep => {
                let ok = unsafe { SetSuspendState(false, false, false) };
                if !ok.as_bool() {
                    return Err(AppError::Platform("SetSuspendState failed".to_string()));
                }
                Ok(())
            }
            SystemCommandKind::Restart => {
                Command::new("shutdown")
                    .args(["/r", "/t", "0"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .map_err(|e| AppError::Platform(format!("Restart failed: {e}")))?;
                Ok(())
            }
            SystemCommandKind::Shutdown => {
                Command::new("shutdown")
                    .args(["/s", "/t", "0"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .map_err(|e| AppError::Platform(format!("Shutdown failed: {e}")))?;
                Ok(())
            }
            SystemCommandKind::EmptyTrash => {
                unsafe {
                    let hr = SHEmptyRecycleBinW(
                        None,
                        PCWSTR::null(),
                        SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
                    );
                    // E_UNEXPECTED (0x8000FFFF) can occur when Recycle Bin is already empty
                    if hr.is_err() && hr.unwrap_err().code().0 as u32 != 0x8000_FFFF {
                        return Err(AppError::Platform("Failed to empty Recycle Bin".to_string()));
                    }
                }
                Ok(())
            }
        }
    }

    fn extract_icon_to_png(&self, target_path: &Path, icon_cache_dir: &Path) -> Option<String> {
        let _com = ComGuard::init();
        let path_str = target_path.to_string_lossy();
        let out_path = cached_icon_path(&path_str, icon_cache_dir);
        if out_path.exists() {
            return Some(out_path.to_string_lossy().to_string());
        }

        // Prefer IShellItemImageFactory for crisp 64x64 icons (also handles shell:AppsFolder\...)
        if extract_shell_item_icon_to_png(&path_str, &out_path) {
            return Some(out_path.to_string_lossy().to_string());
        }

        // Fallback to SHGetFileInfoW for legacy files or targets without a shell image factory
        let wide: Vec<u16> = OsStr::new(target_path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        unsafe {
            let mut shfi = SHFILEINFOW::default();
            let res = SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&mut shfi),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            );
            if res == 0 || shfi.hIcon.is_invalid() {
                return None;
            }
            let hicon = shfi.hIcon;
            let saved = save_hicon_as_png(hicon, &out_path);
            let _ = DestroyIcon(hicon);
            if saved {
                Some(out_path.to_string_lossy().to_string())
            } else {
                None
            }
        }
    }

    fn app_sources_fingerprint(&self, custom_dirs: &[PathBuf]) -> String {
        let mut tokens: Vec<String> = Vec::new();

        for dir in start_menu_dirs() {
            if !dir.exists() {
                continue;
            }
            let mut it = WalkDir::new(&dir).max_depth(5).into_iter();
            while let Some(entry_res) = it.next() {
                let Ok(entry) = entry_res else {
                    continue;
                };
                let path = entry.path();
                if entry.file_type().is_dir() {
                    if is_startup_folder(path) {
                        it.skip_current_dir();
                    }
                    continue;
                }
                if !path.is_file() {
                    continue;
                }
                let ext = path
                    .extension()
                    .and_then(OsStr::to_str)
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                if ext == "lnk" || ext == "url" {
                    tokens.push(file_fingerprint_token(path));
                }
            }
        }

        for dir in desktop_dirs() {
            if !dir.exists() {
                continue;
            }
            if let Ok(read_dir) = std::fs::read_dir(&dir) {
                for entry in read_dir.flatten() {
                    let path = entry.path();
                    if !path.is_file() {
                        continue;
                    }
                    let ext = path
                        .extension()
                        .and_then(OsStr::to_str)
                        .map(|s| s.to_ascii_lowercase())
                        .unwrap_or_default();
                    if matches!(ext.as_str(), "lnk" | "url" | "exe") {
                        tokens.push(file_fingerprint_token(&path));
                    }
                }
            }
        }

        // Track Windows Registry Uninstall & App Paths subkey counts + last-write timestamps (< 1ms)
        for (tag, root, subkey, view) in registry_app_keys() {
            if let Some(tok) = registry_key_fingerprint_token(tag, root, subkey, view) {
                tokens.push(tok);
            }
        }

        // Track immediate package/alias names only (not mtime) so Store/MSIX installs trigger
        // immediately while runtime writes inside app package folders do not cause false positives.
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let base = PathBuf::from(local_app_data);
            for (tag, rel) in [("pkg", "Packages"), ("wapp", "Microsoft\\WindowsApps")] {
                if let Ok(read_dir) = std::fs::read_dir(base.join(rel)) {
                    for entry in read_dir.flatten() {
                        tokens.push(format!("{tag}:{}", entry.file_name().to_string_lossy()));
                    }
                }
            }
        }

        let allowed_exts = ["exe", "lnk", "bat", "cmd", "ps1"];
        for dir in custom_dirs {
            tokens.push(format!("custom_dir:{}", dir.to_string_lossy()));
            if !dir.exists() {
                continue;
            }
            for entry in WalkDir::new(dir).max_depth(3).into_iter().flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let ext = path
                    .extension()
                    .and_then(OsStr::to_str)
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                if allowed_exts.contains(&ext.as_str()) {
                    tokens.push(file_fingerprint_token(path));
                }
            }
        }

        hash_fingerprint_tokens(tokens)
    }
}

fn known_folder_path(folder_id: &GUID) -> Option<PathBuf> {
    unsafe {
        let Ok(pwstr) = SHGetKnownFolderPath(folder_id, KNOWN_FOLDER_FLAG(0), None) else {
            return None;
        };
        let path_str = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.as_ptr() as *const _));
        path_str
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    }
}

fn push_unique_dir(dirs: &mut Vec<PathBuf>, seen: &mut HashSet<String>, dir: PathBuf) {
    let key = normalize_path_key(&dir.to_string_lossy());
    if !key.is_empty() && seen.insert(key) {
        dirs.push(dir);
    }
}

fn start_menu_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();

    if let Some(p) = known_folder_path(&FOLDERID_CommonStartMenu) {
        push_unique_dir(&mut dirs, &mut seen, p);
    } else if let Ok(pd) = std::env::var("ProgramData") {
        push_unique_dir(
            &mut dirs,
            &mut seen,
            PathBuf::from(pd).join("Microsoft\\Windows\\Start Menu"),
        );
    }

    if let Some(p) = known_folder_path(&FOLDERID_StartMenu) {
        push_unique_dir(&mut dirs, &mut seen, p);
    } else if let Ok(ad) = std::env::var("APPDATA") {
        push_unique_dir(
            &mut dirs,
            &mut seen,
            PathBuf::from(ad).join("Microsoft\\Windows\\Start Menu"),
        );
    }

    dirs
}

fn desktop_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();

    if let Some(p) = known_folder_path(&FOLDERID_PublicDesktop) {
        push_unique_dir(&mut dirs, &mut seen, p);
    } else if let Ok(pub_dir) = std::env::var("PUBLIC") {
        push_unique_dir(&mut dirs, &mut seen, PathBuf::from(pub_dir).join("Desktop"));
    }

    if let Some(p) = known_folder_path(&FOLDERID_Desktop) {
        push_unique_dir(&mut dirs, &mut seen, p);
    } else if let Ok(profile) = std::env::var("USERPROFILE") {
        push_unique_dir(&mut dirs, &mut seen, PathBuf::from(profile).join("Desktop"));
    }

    dirs
}

fn is_startup_folder(path: &Path) -> bool {
    path.file_name()
        .and_then(OsStr::to_str)
        .map(|n| n.eq_ignore_ascii_case("startup") || n == "启动")
        .unwrap_or(false)
}

fn normalize_dir_display(path: &Path) -> String {
    let s = path.to_string_lossy().trim().to_string();
    if s.len() > 3 && (s.ends_with('\\') || s.ends_with('/')) {
        s.trim_end_matches(['\\', '/']).to_string()
    } else {
        s
    }
}

fn normalize_path_key(raw: &str) -> String {
    raw.trim()
        .trim_matches('"')
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn is_generic_host_exe(path: &str) -> bool {
    let Some(file_name) = Path::new(path).file_name().and_then(OsStr::to_str) else {
        return false;
    };
    matches!(
        file_name.to_ascii_lowercase().as_str(),
        "explorer.exe"
            | "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "rundll32.exe"
            | "mshta.exe"
            | "wscript.exe"
            | "cscript.exe"
            | "conhost.exe"
            | "wt.exe"
            | "javaw.exe"
            | "java.exe"
            | "python.exe"
            | "pythonw.exe"
            | "msiexec.exe"
            | "mmc.exe"
            | "control.exe"
    )
}

fn is_noise_shortcut_name(lower: &str) -> bool {
    lower.contains("uninstall")
        || lower.contains("卸载")
        || lower.contains("readme")
        || lower.contains("read me")
        || lower.contains("release notes")
        || lower.contains("访问官网")
        || lower.contains("官方网站")
        || lower.contains("检查更新")
        || lower.contains("check for updates")
        || lower == "license"
        || lower.ends_with(" license")
}

fn is_noise_exe_path(path: &Path) -> bool {
    let Some(stem) = path.file_stem().and_then(OsStr::to_str) else {
        return true;
    };
    let lower = stem.to_ascii_lowercase();
    lower.starts_with("unins")
        || lower.contains("uninstall")
        || lower.contains("卸载")
        || matches!(
            lower.as_str(),
            "msiexec"
                | "setup"
                | "install"
                | "installer"
                | "update"
                | "updater"
                | "squirrel"
                | "maintenancetool"
                | "crashhandler"
                | "crashreporter"
                | "elevate"
                | "helper"
        )
}

fn is_document_target(path: &str) -> bool {
    let Some(ext) = Path::new(path).extension().and_then(OsStr::to_str) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "txt" | "pdf" | "chm" | "hlp" | "html" | "htm" | "md" | "rtf" | "doc" | "docx" | "log"
    )
}

fn append_keyword(keywords: &mut String, entry_name: &str, candidate: &str) {
    let trimmed = candidate.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(entry_name.trim()) {
        return;
    }
    let lower = trimmed.to_lowercase();
    if keywords
        .split_whitespace()
        .any(|existing| existing.to_lowercase() == lower)
    {
        return;
    }
    if !keywords.is_empty() {
        keywords.push(' ');
    }
    keywords.push_str(trimmed);
}

#[allow(clippy::too_many_arguments)]
fn scan_shortcut_file(
    adapter: &WindowsAdapter,
    path: &Path,
    root_dir_str: &str,
    source: &str,
    id_prefix: &str,
    allow_exe: bool,
    now: i64,
    icon_cache_dir: &Path,
    results: &mut Vec<AppEntry>,
    seen_names: &mut HashSet<String>,
    target_index: &mut HashMap<String, usize>,
) {
    let ext = path
        .extension()
        .and_then(OsStr::to_str)
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if ext != "lnk" && ext != "url" && !(allow_exe && ext == "exe") {
        return;
    }
    let name = match path.file_stem().and_then(OsStr::to_str) {
        Some(n) if !n.trim().is_empty() => n.trim().to_string(),
        _ => return,
    };
    let lower = name.to_lowercase();
    if is_noise_shortcut_name(&lower) {
        return;
    }
    if ext == "exe" && is_noise_exe_path(path) {
        return;
    }

    let target_path = if ext == "lnk" {
        resolve_lnk_target(path)
    } else if ext == "exe" {
        Some(path.to_string_lossy().to_string())
    } else {
        None
    };

    if let Some(ref target) = target_path {
        if is_document_target(target) {
            return;
        }
        let target_p = Path::new(target);
        if target_p
            .extension()
            .and_then(OsStr::to_str)
            .map(|e| e.eq_ignore_ascii_case("exe"))
            .unwrap_or(false)
            && is_noise_exe_path(target_p)
        {
            return;
        }
        // Skip dead shortcuts pointing to an explicit local drive path that no longer exists
        if target.len() >= 3
            && target.as_bytes()[1] == b':'
            && !target.contains('%')
            && !target_p.exists()
        {
            return;
        }
        if !is_generic_host_exe(target) {
            let target_key = normalize_path_key(target);
            if let Some(&existing_idx) = target_index.get(&target_key) {
                let entry = &mut results[existing_idx];
                append_keyword(&mut entry.keywords, &entry.name, &name);
                return;
            }
        }
    }

    if !seen_names.insert(lower) {
        return;
    }

    let mut keywords = String::new();
    if let Some(ref target) = target_path {
        if !is_generic_host_exe(target) {
            if let Some(stem) = Path::new(target).file_stem().and_then(OsStr::to_str) {
                append_keyword(&mut keywords, &name, stem);
            }
        }
    }

    let icon_path = adapter.extract_icon_to_png(path, icon_cache_dir);
    let exec_path = path.to_string_lossy().to_string();
    let idx = results.len();
    if let Some(ref target) = target_path {
        if !is_generic_host_exe(target) {
            target_index.insert(normalize_path_key(target), idx);
        }
    }
    results.push(AppEntry {
        id: make_entry_id(id_prefix, &exec_path),
        name,
        keywords,
        exec_path,
        target_path,
        args: None,
        working_dir: path.parent().map(|p| p.to_string_lossy().to_string()),
        icon_path,
        source: source.to_string(),
        root_dir: Some(root_dir_str.to_string()),
        hidden: false,
        customized: false,
        updated_at: now,
    });
}

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn open_reg_key(root: HKEY, subkey: &str, sam: REG_SAM_FLAGS) -> Option<RegKeyGuard> {
    let wide = to_wide_null(subkey);
    let mut out = HKEY::default();
    let status = unsafe { RegOpenKeyExW(root, PCWSTR(wide.as_ptr()), 0, sam, &mut out) };
    if status.is_ok() {
        Some(RegKeyGuard(out))
    } else {
        None
    }
}

fn enum_reg_subkeys(hkey: HKEY) -> Vec<String> {
    let mut names = Vec::new();
    let mut index = 0u32;
    let mut buf = [0u16; 260];
    loop {
        let mut len = buf.len() as u32;
        let status = unsafe {
            RegEnumKeyExW(
                hkey,
                index,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
                None,
                windows::core::PWSTR::null(),
                None,
                None,
            )
        };
        if status.is_err() {
            break;
        }
        let s = String::from_utf16_lossy(&buf[..len as usize]);
        if !s.is_empty() {
            names.push(s);
        }
        index += 1;
    }
    names
}

fn read_reg_string(hkey: HKEY, value_name: Option<&str>) -> Option<String> {
    let name_wide = value_name.map(to_wide_null);
    let name_ptr = name_wide
        .as_ref()
        .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
    let mut val_type = REG_VALUE_TYPE(0);
    let mut byte_len = 0u32;
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            name_ptr,
            None,
            Some(&mut val_type),
            None,
            Some(&mut byte_len),
        )
    };
    if status.is_err() || byte_len == 0 || (val_type != REG_SZ && val_type != REG_EXPAND_SZ) {
        return None;
    }
    let mut buf = vec![0u8; byte_len as usize];
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            name_ptr,
            None,
            Some(&mut val_type),
            Some(buf.as_mut_ptr()),
            Some(&mut byte_len),
        )
    };
    if status.is_err() {
        return None;
    }
    let u16_slice: Vec<u16> = buf[..byte_len as usize]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let nul_pos = u16_slice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(u16_slice.len());
    let raw = String::from_utf16_lossy(&u16_slice[..nul_pos]);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if val_type == REG_EXPAND_SZ || trimmed.contains('%') {
        Some(expand_env_vars(trimmed))
    } else {
        Some(trimmed.to_string())
    }
}

fn read_reg_dword(hkey: HKEY, value_name: &str) -> Option<u32> {
    let name_wide = to_wide_null(value_name);
    let mut val_type = REG_VALUE_TYPE(0);
    let mut data = [0u8; 4];
    let mut byte_len = data.len() as u32;
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(name_wide.as_ptr()),
            None,
            Some(&mut val_type),
            Some(data.as_mut_ptr()),
            Some(&mut byte_len),
        )
    };
    if status.is_ok() && val_type == REG_DWORD && byte_len == 4 {
        Some(u32::from_le_bytes(data))
    } else {
        None
    }
}

fn registry_app_keys() -> [(&'static str, HKEY, &'static str, REG_SAM_FLAGS); 6] {
    const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    const APP_PATHS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths";
    [
        ("hklm64_uninst", HKEY_LOCAL_MACHINE, UNINSTALL, KEY_READ | KEY_WOW64_64KEY),
        ("hklm32_uninst", HKEY_LOCAL_MACHINE, UNINSTALL, KEY_READ | KEY_WOW64_32KEY),
        ("hkcu_uninst", HKEY_CURRENT_USER, UNINSTALL, KEY_READ),
        ("hklm64_apppaths", HKEY_LOCAL_MACHINE, APP_PATHS, KEY_READ | KEY_WOW64_64KEY),
        ("hklm32_apppaths", HKEY_LOCAL_MACHINE, APP_PATHS, KEY_READ | KEY_WOW64_32KEY),
        ("hkcu_apppaths", HKEY_CURRENT_USER, APP_PATHS, KEY_READ),
    ]
}

fn registry_key_fingerprint_token(
    tag: &str,
    root: HKEY,
    subkey: &str,
    sam: REG_SAM_FLAGS,
) -> Option<String> {
    let guard = open_reg_key(root, subkey, sam)?;
    let mut subkeys = 0u32;
    let mut last_write = FILETIME::default();
    let status = unsafe {
        RegQueryInfoKeyW(
            guard.0,
            windows::core::PWSTR::null(),
            None,
            None,
            Some(&mut subkeys),
            None,
            None,
            None,
            None,
            None,
            None,
            Some(&mut last_write),
        )
    };
    if status.is_ok() {
        Some(format!(
            "reg:{tag}|{subkeys}|{}:{}",
            last_write.dwHighDateTime, last_write.dwLowDateTime
        ))
    } else {
        None
    }
}

fn clean_display_icon_exe(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_quotes = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next().unwrap_or(rest)
    } else {
        // Strip trailing ",0" / ",-101" icon resource index
        match trimmed.rfind(',') {
            Some(idx) if trimmed[idx + 1..].trim().parse::<i32>().is_ok() => &trimmed[..idx],
            _ => trimmed,
        }
    };
    let expanded = expand_env_vars(without_quotes.trim());
    let path = PathBuf::from(&expanded);
    if path
        .extension()
        .and_then(OsStr::to_str)
        .map(|e| e.eq_ignore_ascii_case("exe"))
        .unwrap_or(false)
        && path.is_file()
        && !is_noise_exe_path(&path)
        && !is_generic_host_exe(&expanded)
    {
        Some(path)
    } else {
        None
    }
}

fn find_exe_in_install_location(install_dir: &Path, display_name: &str) -> Option<PathBuf> {
    if !install_dir.is_dir() {
        return None;
    }
    let Ok(read_dir) = std::fs::read_dir(install_dir) else {
        return None;
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    for entry in read_dir.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let is_exe = p
            .extension()
            .and_then(OsStr::to_str)
            .map(|e| e.eq_ignore_ascii_case("exe"))
            .unwrap_or(false);
        if !is_exe || is_noise_exe_path(&p) {
            continue;
        }
        let p_str = p.to_string_lossy();
        if is_generic_host_exe(&p_str) {
            continue;
        }
        candidates.push(p);
    }
    if candidates.is_empty() {
        return None;
    }
    if candidates.len() == 1 {
        return Some(candidates.remove(0));
    }
    let norm_display: String = display_name
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();
    let norm_folder: String = install_dir
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();

    for c in &candidates {
        let norm_stem: String = c
            .file_stem()
            .and_then(OsStr::to_str)
            .unwrap_or("")
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .flat_map(|ch| ch.to_lowercase())
            .collect();
        if !norm_stem.is_empty()
            && (norm_stem == norm_display
                || norm_display.starts_with(&norm_stem)
                || norm_stem == norm_folder)
        {
            return Some(c.clone());
        }
    }
    None
}

fn is_noise_uninstall_name(lower: &str) -> bool {
    lower.contains("uninstall")
        || lower.contains("卸载")
        || lower.contains("redistributable")
        || lower.contains("security update")
        || lower.contains("hotfix")
        || lower.starts_with("update for ")
        || lower.starts_with("microsoft visual c++ ")
        || lower.contains("language pack")
        || lower.contains("语言包")
}

fn scan_registry_uninstall_apps(
    adapter: &WindowsAdapter,
    now: i64,
    icon_cache_dir: &Path,
    results: &mut Vec<AppEntry>,
    seen_names: &mut HashSet<String>,
    target_index: &mut HashMap<String, usize>,
) {
    const SUBKEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    let roots = [
        (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_32KEY),
        (HKEY_CURRENT_USER, KEY_READ),
    ];

    for (root, sam) in roots {
        let Some(parent) = open_reg_key(root, SUBKEY, sam) else {
            continue;
        };
        for sub_name in enum_reg_subkeys(parent.0) {
            let Some(child) = open_reg_key(parent.0, &sub_name, sam) else {
                continue;
            };
            if read_reg_dword(child.0, "SystemComponent") == Some(1) {
                continue;
            }
            if read_reg_string(child.0, Some("ParentKeyName")).is_some()
                || read_reg_string(child.0, Some("ParentDisplayName")).is_some()
            {
                continue;
            }
            if let Some(rel) = read_reg_string(child.0, Some("ReleaseType")) {
                let r_lower = rel.to_ascii_lowercase();
                if r_lower.contains("update") || r_lower.contains("hotfix") {
                    continue;
                }
            }
            let Some(display_name) = read_reg_string(child.0, Some("DisplayName")) else {
                continue;
            };
            let lower_name = display_name.to_lowercase();
            if is_noise_uninstall_name(&lower_name) {
                continue;
            }

            let exe_path = read_reg_string(child.0, Some("DisplayIcon"))
                .and_then(|s| clean_display_icon_exe(&s))
                .or_else(|| {
                    read_reg_string(child.0, Some("InstallLocation"))
                        .map(|s| PathBuf::from(s.trim_matches('"')))
                        .and_then(|dir| find_exe_in_install_location(&dir, &display_name))
                });
            let Some(exe_path) = exe_path else {
                continue;
            };

            let exe_str = exe_path.to_string_lossy().to_string();
            let target_key = normalize_path_key(&exe_str);
            if let Some(&existing_idx) = target_index.get(&target_key) {
                let entry = &mut results[existing_idx];
                append_keyword(&mut entry.keywords, &entry.name, &display_name);
                continue;
            }
            if !seen_names.insert(lower_name) {
                continue;
            }

            let mut keywords = String::new();
            if let Some(stem) = exe_path.file_stem().and_then(OsStr::to_str) {
                append_keyword(&mut keywords, &display_name, stem);
            }

            let root_dir = compute_top_level_dir(&exe_path);
            let icon_path = adapter.extract_icon_to_png(&exe_path, icon_cache_dir);
            let idx = results.len();
            target_index.insert(target_key, idx);
            results.push(AppEntry {
                id: make_entry_id("reg", &exe_str),
                name: display_name,
                keywords,
                exec_path: exe_str,
                target_path: None,
                args: None,
                working_dir: exe_path.parent().map(|p| p.to_string_lossy().to_string()),
                icon_path,
                source: "registry".to_string(),
                root_dir: Some(root_dir),
                hidden: false,
                customized: false,
                updated_at: now,
            });
        }
    }
}

fn scan_registry_app_paths(
    adapter: &WindowsAdapter,
    now: i64,
    icon_cache_dir: &Path,
    results: &mut Vec<AppEntry>,
    seen_names: &mut HashSet<String>,
    target_index: &mut HashMap<String, usize>,
) {
    const SUBKEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths";
    let roots = [
        (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_32KEY),
        (HKEY_CURRENT_USER, KEY_READ),
    ];

    for (root, sam) in roots {
        let Some(parent) = open_reg_key(root, SUBKEY, sam) else {
            continue;
        };
        for sub_name in enum_reg_subkeys(parent.0) {
            let Some(child) = open_reg_key(parent.0, &sub_name, sam) else {
                continue;
            };
            let Some(raw_path) = read_reg_string(child.0, None) else {
                continue;
            };
            let cleaned = raw_path.trim().trim_matches('"');
            let exe_path = PathBuf::from(cleaned);
            if !exe_path
                .extension()
                .and_then(OsStr::to_str)
                .map(|e| e.eq_ignore_ascii_case("exe"))
                .unwrap_or(false)
                || !exe_path.is_file()
                || is_noise_exe_path(&exe_path)
            {
                continue;
            }
            let exe_str = exe_path.to_string_lossy().to_string();
            if is_generic_host_exe(&exe_str) {
                continue;
            }

            let alias_stem = Path::new(&sub_name)
                .file_stem()
                .and_then(OsStr::to_str)
                .unwrap_or(&sub_name)
                .trim();

            let target_key = normalize_path_key(&exe_str);
            if let Some(&existing_idx) = target_index.get(&target_key) {
                let entry = &mut results[existing_idx];
                append_keyword(&mut entry.keywords, &entry.name, alias_stem);
                continue;
            }

            let display_name = exe_path
                .file_stem()
                .and_then(OsStr::to_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(alias_stem)
                .to_string();
            if !seen_names.insert(display_name.to_lowercase()) {
                continue;
            }

            let mut keywords = String::new();
            append_keyword(&mut keywords, &display_name, alias_stem);

            let root_dir = compute_top_level_dir(&exe_path);
            let icon_path = adapter.extract_icon_to_png(&exe_path, icon_cache_dir);
            let idx = results.len();
            target_index.insert(target_key, idx);
            results.push(AppEntry {
                id: make_entry_id("reg", &exe_str),
                name: display_name,
                keywords,
                exec_path: exe_str,
                target_path: None,
                args: None,
                working_dir: exe_path.parent().map(|p| p.to_string_lossy().to_string()),
                icon_path,
                source: "registry".to_string(),
                root_dir: Some(root_dir),
                hidden: false,
                customized: false,
                updated_at: now,
            });
        }
    }
}

/// Computes the recognized top-level directory for an executable path (e.g. `C:\Program Files`,
/// `%LOCALAPPDATA%\Programs`, `D:\Software`, or `D:\`).
pub(crate) fn compute_top_level_dir(path: &Path) -> String {
    let mut well_known: Vec<String> = Vec::new();
    for env_key in ["ProgramFiles", "ProgramFiles(x86)", "SystemRoot"] {
        if let Ok(v) = std::env::var(env_key) {
            let trimmed = normalize_dir_display(Path::new(&v));
            if !trimmed.is_empty() {
                well_known.push(trimmed);
            }
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let local_path = PathBuf::from(&local);
        well_known.push(normalize_dir_display(&local_path.join("Programs")));
        well_known.push(normalize_dir_display(&local_path));
    }
    if let Ok(roaming) = std::env::var("APPDATA") {
        well_known.push(normalize_dir_display(Path::new(&roaming)));
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        well_known.push(normalize_dir_display(&PathBuf::from(profile).join("scoop\\apps")));
    }

    // Match longest well-known prefix first so %LOCALAPPDATA%\Programs wins over %LOCALAPPDATA%
    well_known.sort_by(|a, b| b.len().cmp(&a.len()));

    let norm_target = normalize_path_key(&path.to_string_lossy());
    for root in well_known {
        let norm_root = normalize_path_key(&root);
        if norm_target == norm_root
            || (norm_target.starts_with(&norm_root)
                && norm_target.as_bytes().get(norm_root.len()) == Some(&b'\\'))
        {
            return root;
        }
    }

    // Generic fallback: <Drive>:\<TopFolder> for nested paths, or <Drive>:\ for drive root files
    let parent = path.parent().unwrap_or(path);
    let mut prefix = String::new();
    let mut has_root = false;
    let mut first_normal: Option<String> = None;
    for comp in parent.components() {
        match comp {
            Component::Prefix(p) => prefix = p.as_os_str().to_string_lossy().to_string(),
            Component::RootDir => has_root = true,
            Component::Normal(n) => {
                first_normal = Some(n.to_string_lossy().to_string());
                break;
            }
            _ => {}
        }
    }
    if !prefix.is_empty() {
        if let Some(first) = first_normal {
            return format!("{prefix}\\{first}");
        }
        return if has_root { format!("{prefix}\\") } else { prefix };
    }
    normalize_dir_display(parent)
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn shell_execute_open(
    target: &str,
    args: Option<&str>,
    working_dir: Option<&str>,
) -> Result<(), AppError> {
    let _com = ComGuard::init();
    let verb_w = to_wide_null("open");
    let target_w = to_wide_null(target);
    let args_w = args.filter(|s| !s.trim().is_empty()).map(to_wide_null);
    let wd_w = working_dir
        .filter(|s| !s.trim().is_empty())
        .map(to_wide_null);

    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(target_w.as_ptr()),
            args_w
                .as_ref()
                .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
            wd_w.as_ref()
                .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
            SW_SHOWNORMAL,
        )
    };

    let code = res.0 as isize;
    if code <= 32 {
        return Err(AppError::Platform(format!(
            "Failed to launch '{target}' (ShellExecute code {code})"
        )));
    }
    Ok(())
}

fn cached_icon_path(key: &str, icon_cache_dir: &Path) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(key.to_lowercase().as_bytes());
    let hash = hex::encode(hasher.finalize());
    icon_cache_dir.join(format!("v2_{}.png", &hash[..20]))
}

fn extract_shell_item_icon_to_png(parsing_name: &str, out_path: &Path) -> bool {
    let wide: Vec<u16> = OsStr::new(parsing_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let Ok(factory) =
            SHCreateItemFromParsingName::<PCWSTR, _, IShellItemImageFactory>(PCWSTR(wide.as_ptr()), None)
        else {
            return false;
        };

        let size = SIZE {
            cx: ICON_SIZE_PX,
            cy: ICON_SIZE_PX,
        };
        let hbitmap = factory
            .GetImage(size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
            .or_else(|_| factory.GetImage(size, SIIGBF_BIGGERSIZEOK | SIIGBF_RESIZETOFIT));

        let Ok(hbitmap) = hbitmap else {
            return false;
        };
        if hbitmap.is_invalid() {
            return false;
        }
        let saved = save_hbitmap_as_png(hbitmap, out_path, true);
        let _ = DeleteObject(hbitmap);
        saved
    }
}

fn resolve_lnk_target(lnk_path: &Path) -> Option<String> {
    let wide: Vec<u16> = OsStr::new(lnk_path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistFile = link.cast().ok()?;
        persist.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;

        let mut buf = [0u16; 1024];
        let mut find_data = WIN32_FIND_DATAW::default();
        if link
            .GetPath(&mut buf, &mut find_data, SLGP_RAWPATH.0 as u32)
            .is_err()
        {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        if len == 0 {
            return None;
        }
        let raw = String::from_utf16_lossy(&buf[..len]);
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        // Expand common environment variables like %SystemRoot% or %ProgramFiles% if present
        let expanded = expand_env_vars(trimmed);
        if expanded.is_empty() {
            None
        } else {
            Some(expanded)
        }
    }
}

fn expand_env_vars(input: &str) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let var_name = &after[..end];
            if !var_name.is_empty() {
                if let Ok(val) = std::env::var(var_name) {
                    out.push_str(&val);
                    rest = &after[end + 1..];
                    continue;
                }
            }
            out.push('%');
            out.push_str(var_name);
            out.push('%');
            rest = &after[end + 1..];
        } else {
            out.push('%');
            out.push_str(after);
            return out;
        }
    }
    out.push_str(rest);
    out
}

unsafe fn save_hbitmap_as_png(
    hbm: HBITMAP,
    out_path: &Path,
    maybe_premultiplied: bool,
) -> bool {
    if hbm.is_invalid() {
        return false;
    }
    let mut bmp = BITMAP::default();
    let got = GetObjectW(
        hbm,
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut bmp as *mut BITMAP as *mut _),
    );
    if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight == 0 {
        return false;
    }

    let width = bmp.bmWidth as u32;
    let height = bmp.bmHeight.unsigned_abs();
    let hdc = CreateCompatibleDC(None);
    if hdc.is_invalid() {
        return false;
    }

    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let lines = GetDIBits(
        hdc,
        hbm,
        0,
        height,
        Some(pixels.as_mut_ptr() as *mut _),
        &mut bmi,
        DIB_RGB_COLORS,
    );
    let _ = DeleteDC(hdc);

    if lines == 0 {
        return false;
    }

    // Convert BGRA -> RGBA and track alpha presence & premultiplication
    let mut any_alpha = false;
    let mut has_rgb_above_alpha = false;
    for chunk in pixels.chunks_exact_mut(4) {
        chunk.swap(0, 2); // B <-> R
        let a = chunk[3];
        if a != 0 {
            any_alpha = true;
            if chunk[0] > a || chunk[1] > a || chunk[2] > a {
                has_rgb_above_alpha = true;
            }
        }
    }

    if !any_alpha {
        for chunk in pixels.chunks_exact_mut(4) {
            if chunk[0] != 0 || chunk[1] != 0 || chunk[2] != 0 {
                chunk[3] = 255;
            }
        }
    } else if maybe_premultiplied && !has_rgb_above_alpha {
        for chunk in pixels.chunks_exact_mut(4) {
            let a = chunk[3] as u32;
            if a > 0 && a < 255 {
                chunk[0] = ((chunk[0] as u32 * 255 + a / 2) / a).min(255) as u8;
                chunk[1] = ((chunk[1] as u32 * 255 + a / 2) / a).min(255) as u8;
                chunk[2] = ((chunk[2] as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }

    if let Some(img) = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(width, height, pixels) {
        img.save(out_path).is_ok()
    } else {
        false
    }
}

unsafe fn save_hicon_as_png(
    hicon: windows::Win32::UI::WindowsAndMessaging::HICON,
    out_path: &Path,
) -> bool {
    let mut icon_info = ICONINFO::default();
    if GetIconInfo(hicon, &mut icon_info).is_err() {
        return false;
    }

    let hbm_color = icon_info.hbmColor;
    let hbm_mask = icon_info.hbmMask;
    let result = save_hbitmap_as_png(hbm_color, out_path, false);

    if !hbm_color.is_invalid() {
        let _ = DeleteObject(hbm_color);
    }
    if !hbm_mask.is_invalid() {
        let _ = DeleteObject(hbm_mask);
    }
    result
}

fn scan_uwp_start_apps(
    now: i64,
    icon_cache_dir: &Path,
    seen_names: &mut HashSet<String>,
    target_index: &HashMap<String, usize>,
) -> Result<Vec<AppEntry>, AppError> {
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; Get-StartApps | Select-Object Name, AppID | ConvertTo-Json -Compress",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;

    if !output.status.success() {
        return Ok(Vec::new());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let items: Vec<StartAppItem> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed).unwrap_or_default()
    } else if let Ok(single) = serde_json::from_str::<StartAppItem>(trimmed) {
        vec![single]
    } else {
        Vec::new()
    };

    let mut apps = Vec::new();
    for item in items {
        let (Some(name), Some(app_id)) = (item.name, item.app_id) else {
            continue;
        };
        let name = name.trim().to_string();
        let app_id = app_id.trim().to_string();
        if name.is_empty() || app_id.is_empty() {
            continue;
        }
        let lower = name.to_lowercase();
        if is_noise_shortcut_name(&lower) {
            continue;
        }
        if target_index.contains_key(&normalize_path_key(&app_id)) {
            continue;
        }
        if !seen_names.insert(lower) {
            continue;
        }
        let exec_path = format!("shell:AppsFolder\\{app_id}");
        let icon_out = cached_icon_path(&exec_path, icon_cache_dir);
        let icon_path = if icon_out.exists() || extract_shell_item_icon_to_png(&exec_path, &icon_out) {
            Some(icon_out.to_string_lossy().to_string())
        } else {
            None
        };
        apps.push(AppEntry {
            id: make_entry_id("uwp", &app_id),
            name,
            keywords: app_id,
            exec_path,
            target_path: None,
            args: None,
            working_dir: None,
            icon_path,
            source: "uwp".to_string(),
            root_dir: Some("shell:AppsFolder".to_string()),
            hidden: false,
            customized: false,
            updated_at: now,
        });
    }
    Ok(apps)
}

fn split_args(input: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in input.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_windows_env_vars() {
        std::env::set_var("XSTARTER_TEST_VAR", r"E:\app\xstarter");
        assert_eq!(
            expand_env_vars(r"%XSTARTER_TEST_VAR%\xstarter.exe"),
            r"E:\app\xstarter\xstarter.exe"
        );
        assert_eq!(expand_env_vars(r"C:\plain\path.exe"), r"C:\plain\path.exe");
    }

    #[test]
    fn extracts_icon_for_system_executable() {
        let adapter = WindowsAdapter;
        let cache = std::env::temp_dir().join(format!("xstarter_icon_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&cache);
        let notepad = PathBuf::from(r"C:\Windows\System32\notepad.exe");
        if notepad.exists() {
            let icon = adapter.extract_icon_to_png(&notepad, &cache);
            assert!(icon.is_some(), "expected icon extracted for notepad.exe");
            let icon_path = PathBuf::from(icon.unwrap());
            assert!(icon_path.exists());
            assert!(std::fs::metadata(&icon_path).unwrap().len() > 100);
        }
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn scans_start_menu_and_uwp_with_icons() {
        let adapter = WindowsAdapter;
        let cache = std::env::temp_dir().join(format!("xstarter_scan_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&cache);
        let entries = adapter.scan_system_apps(&cache).expect("scan_system_apps");
        let start_total = entries.iter().filter(|e| e.source == "start_menu").count();
        let desktop_total = entries.iter().filter(|e| e.source == "desktop").count();
        let registry_total = entries.iter().filter(|e| e.source == "registry").count();
        let start_with_icon = entries
            .iter()
            .filter(|e| e.source == "start_menu" && e.icon_path.is_some())
            .count();
        let start_with_target = entries
            .iter()
            .filter(|e| e.source == "start_menu" && e.target_path.is_some())
            .count();
        let uwp_total = entries.iter().filter(|e| e.source == "uwp").count();
        let uwp_with_icon = entries
            .iter()
            .filter(|e| e.source == "uwp" && e.icon_path.is_some())
            .count();
        assert!(
            entries.iter().all(|e| e.root_dir.as_deref().map(|s| !s.is_empty()).unwrap_or(false)),
            "expected every scanned entry to have a recognized root_dir"
        );
        eprintln!(
            "start_menu: {start_with_icon}/{start_total} icons, {start_with_target}/{start_total} targets; desktop: {desktop_total}; registry: {registry_total}; uwp: {uwp_with_icon}/{uwp_total} icons"
        );
        if start_total > 0 {
            assert!(start_with_icon > 0);
        }
        if uwp_total > 0 {
            assert!(uwp_with_icon > 0, "expected UWP apps to have extracted icons");
        }
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn computes_top_level_dir_for_standard_and_custom_drive_paths() {
        assert_eq!(
            compute_top_level_dir(Path::new(r"D:\Software\Everything\Everything.exe")),
            r"D:\Software"
        );
        assert_eq!(
            compute_top_level_dir(Path::new(r"E:\StandaloneTool.exe")),
            r"E:\"
        );
        if let Ok(pf) = std::env::var("ProgramFiles") {
            let sample = PathBuf::from(&pf).join(r"Git\git-bash.exe");
            assert_eq!(
                compute_top_level_dir(&sample).to_lowercase(),
                normalize_dir_display(Path::new(&pf)).to_lowercase()
            );
        }
    }

    #[test]
    fn resolves_exe_from_display_icon_and_install_location() {
        let dir = std::env::temp_dir().join(format!(
            "xstarter_reg_parse_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let app_exe = dir.join("MyApp.exe");
        let uninst_exe = dir.join("unins000.exe");
        std::fs::write(&app_exe, b"MZ").expect("write app exe");
        std::fs::write(&uninst_exe, b"MZ").expect("write unins exe");

        let quoted = format!("\"{}\",0", app_exe.to_string_lossy());
        assert_eq!(clean_display_icon_exe(&quoted), Some(app_exe.clone()));

        let unquoted = format!("{}, -101", app_exe.to_string_lossy());
        assert_eq!(clean_display_icon_exe(&unquoted), Some(app_exe.clone()));

        let uninst_raw = format!("{},0", uninst_exe.to_string_lossy());
        assert_eq!(clean_display_icon_exe(&uninst_raw), None);

        assert_eq!(
            find_exe_in_install_location(&dir, "MyApp 2.0"),
            Some(app_exe.clone())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn app_sources_fingerprint_tracks_custom_dir_install_and_removal() {
        let adapter = WindowsAdapter;
        let dir = std::env::temp_dir().join(format!(
            "xstarter_fp_test_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let custom = vec![dir.clone()];
        let fp_before = adapter.app_sources_fingerprint(&custom);

        let fake_app = dir.join("NewTool.exe");
        std::fs::write(&fake_app, b"MZ").expect("write fake app");
        let fp_after_add = adapter.app_sources_fingerprint(&custom);
        assert_ne!(fp_before, fp_after_add, "expected fingerprint to change after adding exe");

        std::fs::remove_file(&fake_app).expect("remove fake app");
        let fp_after_remove = adapter.app_sources_fingerprint(&custom);
        assert_eq!(
            fp_before, fp_after_remove,
            "expected fingerprint to match original after removing exe"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
