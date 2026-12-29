use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use chrono::Utc;
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use crate::error::AppError;
use crate::models::{AppEntry, SystemCommandKind};
use crate::platform::linux_runtime::{
    build_launch_env_plan, collect_application_dirs_with, collect_icon_roots_with,
    collect_prefix_bin_dirs, collect_prefix_lib_dirs, collect_runtime_prefixes_with,
    detect_self_runtime_prefix_with, find_owning_prefix, patch_autostart_desktop_content,
    remap_absolute_path_in_prefix, remap_desktop_exec_for_prefix, DesktopOrigin,
    HOST_FALLBACK_BIN_DIRS,
};
use crate::platform::{
    file_fingerprint_token, hash_fingerprint_tokens, make_entry_id, split_shell_args,
    PlatformAdapter,
};

const TERMINAL_EXEC_PREFIX: &str = "xstarter-terminal:";

pub struct LinuxAdapter;

#[derive(Debug, Default)]
struct ParsedDesktopEntry {
    name: String,
    localized_name: Option<String>,
    generic_name: Option<String>,
    keywords: Vec<String>,
    exec: String,
    try_exec: Option<String>,
    path: Option<String>,
    icon: Option<String>,
    terminal: bool,
}

impl PlatformAdapter for LinuxAdapter {
    fn scan_system_apps(&self, icon_cache_dir: &Path) -> Result<Vec<AppEntry>, AppError> {
        let _ = std::fs::create_dir_all(icon_cache_dir);
        let now = Utc::now().timestamp_millis();
        let runtime_prefixes = collect_runtime_prefixes();
        let app_dirs = collect_application_dirs(&runtime_prefixes);
        let icon_roots = collect_icon_roots(&runtime_prefixes);
        let active_theme = detect_icon_theme();
        let has_flatpak_spawn = resolve_executable("flatpak-spawn", &[]).is_some();

        let mut results = Vec::new();
        let mut seen_desktop_ids: HashSet<String> = HashSet::new();
        let mut seen_names: HashSet<String> = HashSet::new();
        let mut icon_lookup_cache: HashMap<String, Option<String>> = HashMap::new();

        for scan_dir in app_dirs {
            let base_dir = &scan_dir.dir;
            if !base_dir.exists() {
                continue;
            }
            let preferred_icon_prefix = match &scan_dir.origin {
                DesktopOrigin::RuntimePrefix(p) | DesktopOrigin::MountedHost(p) => Some(p.as_path()),
                DesktopOrigin::Host => None,
            };
            let origin_cache_tag = preferred_icon_prefix
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();

            for entry in WalkDir::new(base_dir)
                .follow_links(true)
                .max_depth(3)
                .into_iter()
                .flatten()
            {
                let path = entry.path();
                if !path.is_file() || path.extension().and_then(OsStr::to_str) != Some("desktop") {
                    continue;
                }

                // Per XDG Desktop Entry spec: desktop-file ID is relative path with '/' -> '-'
                let desktop_id = path
                    .strip_prefix(base_dir)
                    .ok()
                    .map(|rel| rel.to_string_lossy().replace('/', "-"))
                    .unwrap_or_else(|| path.to_string_lossy().to_string());

                // Higher-priority XDG/runtime dirs override lower-priority entries with the same desktop ID
                if !seen_desktop_ids.insert(desktop_id.to_lowercase()) {
                    continue;
                }

                let Ok(content) = std::fs::read_to_string(path) else {
                    continue;
                };
                let Some(parsed) = parse_desktop_entry(&content) else {
                    continue;
                };

                if let Some(ref try_exec) = parsed.try_exec {
                    if !try_exec_exists(try_exec, &scan_dir.origin) {
                        continue;
                    }
                }

                let display_name = parsed
                    .localized_name
                    .clone()
                    .unwrap_or_else(|| parsed.name.clone());

                if !seen_names.insert(display_name.to_lowercase()) {
                    continue;
                }

                let mut kw_parts: Vec<String> = Vec::new();
                if parsed.name != display_name {
                    kw_parts.push(parsed.name.clone());
                }
                if let Some(ref gn) = parsed.generic_name {
                    if !gn.eq_ignore_ascii_case(&display_name) {
                        kw_parts.push(gn.clone());
                    }
                }
                kw_parts.extend(parsed.keywords);

                let icon_path = parsed.icon.as_deref().and_then(|icon_name| {
                    let cache_key = if Path::new(icon_name).is_absolute() {
                        format!("{origin_cache_tag}|{icon_name}")
                    } else {
                        icon_name.to_string()
                    };
                    if let Some(cached) = icon_lookup_cache.get(&cache_key) {
                        return cached.clone();
                    }
                    let resolved = resolve_and_cache_icon(
                        icon_name,
                        &icon_roots,
                        active_theme.as_deref(),
                        preferred_icon_prefix,
                        icon_cache_dir,
                    );
                    icon_lookup_cache.insert(cache_key, resolved.clone());
                    resolved
                });

                let (resolved_exec, resolved_wd) = match &scan_dir.origin {
                    DesktopOrigin::RuntimePrefix(prefix) => {
                        let exec = remap_desktop_exec_for_prefix(&parsed.exec, prefix, |p| p.is_file());
                        let wd = parsed.path.map(|wd| {
                            remap_absolute_path_in_prefix(&wd, prefix, false, |p| p.is_dir())
                                .map(|p| p.to_string_lossy().to_string())
                                .unwrap_or(wd)
                        });
                        (exec, wd)
                    }
                    DesktopOrigin::MountedHost(_) => {
                        // Inside a sandbox where host apps come from /run/host, delegate via flatpak-spawn when needed
                        let exec = if has_flatpak_spawn && !exec_binary_available_locally(&parsed.exec) {
                            format!("flatpak-spawn --host {}", parsed.exec)
                        } else {
                            parsed.exec
                        };
                        (exec, parsed.path)
                    }
                    DesktopOrigin::Host => (parsed.exec, parsed.path),
                };

                let exec_path = if parsed.terminal {
                    format!("{TERMINAL_EXEC_PREFIX}{resolved_exec}")
                } else {
                    resolved_exec
                };

                results.push(AppEntry {
                    id: make_entry_id("linux", &desktop_id),
                    name: display_name,
                    keywords: kw_parts.join(" "),
                    exec_path,
                    target_path: Some(path.to_string_lossy().to_string()),
                    args: None,
                    working_dir: resolved_wd,
                    icon_path,
                    source: "start_menu".to_string(),
                    root_dir: Some(base_dir.to_string_lossy().to_string()),
                    hidden: false,
                    customized: false,
                    updated_at: now,
                });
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
        let runtime_prefixes = collect_runtime_prefixes();
        let icon_roots = collect_icon_roots(&runtime_prefixes);
        let active_theme = detect_icon_theme();
        let mut results = Vec::new();

        for entry in WalkDir::new(dir)
            .follow_links(true)
            .max_depth(3)
            .into_iter()
            .flatten()
        {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let ext = path.extension().and_then(OsStr::to_str).unwrap_or("");
            let ext_lower = ext.to_ascii_lowercase();

            if ext_lower == "desktop" {
                if let Ok(content) = std::fs::read_to_string(path) {
                    if let Some(parsed) = parse_desktop_entry(&content) {
                        let owning_prefix = find_owning_prefix(path, &runtime_prefixes);
                        let display_name = parsed
                            .localized_name
                            .clone()
                            .unwrap_or_else(|| parsed.name.clone());
                        let icon_path = parsed.icon.as_deref().and_then(|ic| {
                            resolve_and_cache_icon(
                                ic,
                                &icon_roots,
                                active_theme.as_deref(),
                                owning_prefix.map(PathBuf::as_path),
                                icon_cache_dir,
                            )
                        });
                        let resolved_exec = match owning_prefix {
                            Some(prefix) => {
                                remap_desktop_exec_for_prefix(&parsed.exec, prefix, |p| p.is_file())
                            }
                            None => parsed.exec,
                        };
                        let exec_path = if parsed.terminal {
                            format!("{TERMINAL_EXEC_PREFIX}{resolved_exec}")
                        } else {
                            resolved_exec
                        };
                        let working_dir = parsed
                            .path
                            .map(|wd| match owning_prefix {
                                Some(prefix) => {
                                    remap_absolute_path_in_prefix(&wd, prefix, false, |p| p.is_dir())
                                        .map(|p| p.to_string_lossy().to_string())
                                        .unwrap_or(wd)
                                }
                                None => wd,
                            })
                            .or_else(|| path.parent().map(|p| p.to_string_lossy().to_string()));
                        results.push(AppEntry {
                            id: make_entry_id("custom", &path.to_string_lossy()),
                            name: display_name,
                            keywords: parsed.keywords.join(" "),
                            exec_path,
                            target_path: Some(path.to_string_lossy().to_string()),
                            args: None,
                            working_dir,
                            icon_path,
                            source: "custom_dir".to_string(),
                            root_dir: Some(dir.to_string_lossy().to_string()),
                            hidden: false,
                            customized: false,
                            updated_at: now,
                        });
                    }
                }
                continue;
            }

            let is_known_ext = matches!(ext_lower.as_str(), "sh" | "bash" | "zsh" | "appimage");
            let is_executable = is_executable_file(path);
            if !is_known_ext && !is_executable {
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
                keywords: ext.to_string(),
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

        // Terminal=true desktop entries
        if let Some(inner_cmd) = trimmed.strip_prefix(TERMINAL_EXEC_PREFIX) {
            let full = match args.filter(|s| !s.trim().is_empty()) {
                Some(a) => format!("{inner_cmd} {a}"),
                None => inner_cmd.to_string(),
            };
            return launch_in_terminal(&full, working_dir);
        }

        // Direct `.desktop` file path added manually
        if trimmed.ends_with(".desktop") && Path::new(trimmed).is_file() {
            if let Ok(content) = std::fs::read_to_string(trimmed) {
                if let Some(parsed) = parse_desktop_entry(&content) {
                    let runtime_prefixes = collect_runtime_prefixes();
                    let owning_prefix = find_owning_prefix(Path::new(trimmed), &runtime_prefixes);
                    let resolved_exec = match owning_prefix {
                        Some(prefix) => {
                            remap_desktop_exec_for_prefix(&parsed.exec, prefix, |p| p.is_file())
                        }
                        None => parsed.exec,
                    };
                    let remapped_path = parsed.path.map(|wd| match owning_prefix {
                        Some(prefix) => {
                            remap_absolute_path_in_prefix(&wd, prefix, false, |p| p.is_dir())
                                .map(|p| p.to_string_lossy().to_string())
                                .unwrap_or(wd)
                        }
                        None => wd,
                    });
                    let wd = working_dir.or(remapped_path.as_deref());
                    if parsed.terminal {
                        return launch_in_terminal(&resolved_exec, wd);
                    }
                    return spawn_parsed_command(&resolved_exec, args, wd);
                }
            }
        }

        // Shell scripts
        let lower = trimmed.to_ascii_lowercase();
        if (lower.ends_with(".sh") || lower.ends_with(".bash") || lower.ends_with(".zsh"))
            && Path::new(trimmed).is_file()
        {
            let shell = if lower.ends_with(".zsh") {
                "zsh"
            } else if lower.ends_with(".bash") {
                "bash"
            } else {
                "sh"
            };
            let runtime_prefixes = collect_runtime_prefixes();
            let target_prefix = find_owning_prefix(Path::new(trimmed), &runtime_prefixes).cloned();
            let shell_bin = resolve_executable(shell, &[])
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| shell.to_string());
            let mut cmd = Command::new(&shell_bin);
            apply_launch_env_for_target(&mut cmd, target_prefix.as_deref());
            cmd.arg(trimmed)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            if let Some(a) = args.filter(|s| !s.trim().is_empty()) {
                for part in split_shell_args(a) {
                    cmd.arg(part);
                }
            }
            if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty()) {
                cmd.current_dir(wd);
            }
            cmd.spawn()
                .map_err(|e| AppError::Platform(format!("Failed to launch script '{trimmed}': {e}")))?;
            return Ok(());
        }

        spawn_parsed_command(trimmed, args, working_dir)
    }

    fn execute_system_command(&self, cmd: SystemCommandKind) -> Result<(), AppError> {
        match cmd {
            SystemCommandKind::Lock => try_command_chain(
                &[
                    ("loginctl", &["lock-session"]),
                    ("xdg-screensaver", &["lock"]),
                    ("qdbus6", &["org.freedesktop.ScreenSaver", "/ScreenSaver", "Lock"]),
                    ("qdbus", &["org.freedesktop.ScreenSaver", "/ScreenSaver", "Lock"]),
                    (
                        "dbus-send",
                        &[
                            "--type=method_call",
                            "--dest=org.gnome.ScreenSaver",
                            "/org/gnome/ScreenSaver",
                            "org.gnome.ScreenSaver.Lock",
                        ],
                    ),
                    ("swaylock", &[]),
                    ("hyprlock", &[]),
                ],
                "Lock screen",
            ),
            SystemCommandKind::Sleep => try_command_chain(
                &[("systemctl", &["suspend"]), ("loginctl", &["suspend"])],
                "Sleep",
            ),
            SystemCommandKind::Restart => try_command_chain(
                &[("systemctl", &["reboot"]), ("loginctl", &["reboot"])],
                "Restart",
            ),
            SystemCommandKind::Shutdown => try_command_chain(
                &[("systemctl", &["poweroff"]), ("loginctl", &["poweroff"])],
                "Shut down",
            ),
            SystemCommandKind::EmptyTrash => {
                if try_command_chain(
                    &[
                        ("gio", &["trash", "--empty"]),
                        ("kioclient5", &["emptytrash"]),
                        ("kioclient", &["emptytrash"]),
                    ],
                    "Empty trash",
                )
                .is_ok()
                {
                    return Ok(());
                }
                empty_xdg_trash_direct()
            }
        }
    }

    fn extract_icon_to_png(&self, target_path: &Path, icon_cache_dir: &Path) -> Option<String> {
        if target_path.extension().and_then(OsStr::to_str) == Some("desktop") {
            let content = std::fs::read_to_string(target_path).ok()?;
            let parsed = parse_desktop_entry(&content)?;
            let icon_name = parsed.icon?;
            let runtime_prefixes = collect_runtime_prefixes();
            let owning_prefix = find_owning_prefix(target_path, &runtime_prefixes);
            let icon_roots = collect_icon_roots(&runtime_prefixes);
            let active_theme = detect_icon_theme();
            return resolve_and_cache_icon(
                &icon_name,
                &icon_roots,
                active_theme.as_deref(),
                owning_prefix.map(PathBuf::as_path),
                icon_cache_dir,
            );
        }
        None
    }

    fn app_sources_fingerprint(&self, custom_dirs: &[PathBuf]) -> String {
        let mut tokens: Vec<String> = Vec::new();
        let runtime_prefixes = collect_runtime_prefixes();
        let app_dirs = collect_application_dirs(&runtime_prefixes);

        for scan_dir in app_dirs {
            let base_dir = &scan_dir.dir;
            if !base_dir.exists() {
                continue;
            }
            for entry in WalkDir::new(base_dir)
                .follow_links(true)
                .max_depth(3)
                .into_iter()
                .flatten()
            {
                let path = entry.path();
                if path.is_file() && path.extension().and_then(OsStr::to_str) == Some("desktop") {
                    tokens.push(file_fingerprint_token(path));
                }
            }
        }

        for dir in custom_dirs {
            tokens.push(format!("custom_dir:{}", dir.to_string_lossy()));
            if !dir.exists() {
                continue;
            }
            for entry in WalkDir::new(dir)
                .follow_links(true)
                .max_depth(3)
                .into_iter()
                .flatten()
            {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let ext = path
                    .extension()
                    .and_then(OsStr::to_str)
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                let is_known_ext =
                    matches!(ext.as_str(), "desktop" | "sh" | "bash" | "zsh" | "appimage");
                if is_known_ext || is_executable_file(path) {
                    tokens.push(file_fingerprint_token(path));
                }
            }
        }

        hash_fingerprint_tokens(tokens)
    }
}

pub fn detect_self_runtime_prefix() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    detect_self_runtime_prefix_with(
        exe.as_deref(),
        |k| std::env::var(k).ok(),
        |p| p.is_dir(),
    )
}

fn collect_runtime_prefixes() -> Vec<PathBuf> {
    let exe = std::env::current_exe().ok();
    collect_runtime_prefixes_with(
        exe.as_deref(),
        |k| std::env::var(k).ok(),
        |p| p.is_dir(),
    )
}

fn collect_application_dirs(
    runtime_prefixes: &[PathBuf],
) -> Vec<crate::platform::linux_runtime::AppScanDir> {
    collect_application_dirs_with(runtime_prefixes, |k| std::env::var(k).ok(), |p| p.is_dir())
}

fn collect_icon_roots(runtime_prefixes: &[PathBuf]) -> Vec<PathBuf> {
    collect_icon_roots_with(runtime_prefixes, |k| std::env::var(k).ok(), |p| p.is_dir())
}

fn apply_launch_env_for_target(cmd: &mut Command, target_prefix: Option<&Path>) {
    let self_prefix = detect_self_runtime_prefix();
    let plan = build_launch_env_plan(
        self_prefix.as_deref(),
        target_prefix,
        |k| std::env::var(k).ok(),
        |p| p.is_dir(),
    );
    for key in plan.remove {
        cmd.env_remove(key);
    }
    for (k, v) in plan.set {
        cmd.env(k, v);
    }
}

/// Open a URL or local path using host-sanitized `xdg-open` / `gio open` when `xstarter`
/// runs from a user-space runtime prefix, avoiding runtime `LD_LIBRARY_PATH` leaks into the
/// host browser or file manager. Returns `Ok(false)` on standard system installs.
pub fn open_with_host_env(target: &str) -> Result<bool, AppError> {
    let Some(self_prefix) = detect_self_runtime_prefix() else {
        return Ok(false);
    };
    let runtime_prefixes = collect_runtime_prefixes();
    let candidates: &[(&str, &[&str])] = &[("xdg-open", &[target]), ("gio", &["open", target])];
    let mut last_err = String::new();
    for (bin, args) in candidates {
        let Some(resolved) = resolve_host_executable(bin, Some(&self_prefix)) else {
            continue;
        };
        let target_prefix = find_owning_prefix(&resolved, &runtime_prefixes).cloned();
        let mut cmd = Command::new(&resolved);
        apply_launch_env_for_target(&mut cmd, target_prefix.as_deref());
        cmd.args(*args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match cmd.spawn() {
            Ok(_) => return Ok(true),
            Err(e) => last_err = format!("{bin}: {e}"),
        }
    }
    if last_err.is_empty() {
        Ok(false)
    } else {
        Err(AppError::Platform(format!(
            "Failed to open '{target}' ({last_err})"
        )))
    }
}

/// When `xstarter` runs inside a user-space runtime prefix, ensure the generated
/// `~/.config/autostart/xstarter.desktop` injects its runtime `LD_LIBRARY_PATH`
/// so GUI login sessions (which do not source `.bashrc`) can start it reliably.
pub fn patch_autostart_entry_for_runtime() {
    let Some(self_prefix) = detect_self_runtime_prefix() else {
        return;
    };
    let mut autostart_dirs: Vec<PathBuf> = Vec::new();
    if let Some(xdg_cfg) = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
    {
        autostart_dirs.push(PathBuf::from(xdg_cfg).join("autostart"));
    }
    // `auto-launch` writes directly to `$HOME/.config/autostart` even when `XDG_CONFIG_HOME` is set
    if let Ok(home) = std::env::var("HOME") {
        let default_dir = PathBuf::from(home).join(".config").join("autostart");
        if !autostart_dirs.contains(&default_dir) {
            autostart_dirs.push(default_dir);
        }
    }
    if autostart_dirs.is_empty() {
        return;
    }

    let lib_dirs = collect_prefix_lib_dirs(&self_prefix, |p| p.is_dir());
    let appimage = std::env::var("APPIMAGE").ok();

    for autostart_dir in autostart_dirs {
        for name in ["xstarter.desktop", "com.xstarter.app.desktop"] {
            let desktop_path = autostart_dir.join(name);
            if !desktop_path.is_file() {
                continue;
            }
            if let Ok(content) = std::fs::read_to_string(&desktop_path) {
                if let Some(patched) = patch_autostart_desktop_content(
                    &content,
                    &self_prefix,
                    &lib_dirs,
                    appimage.as_deref(),
                ) {
                    let _ = std::fs::write(&desktop_path, patched);
                }
            }
        }
    }
}

fn spawn_parsed_command(
    exec_line: &str,
    extra_args: Option<&str>,
    working_dir: Option<&str>,
) -> Result<(), AppError> {
    let mut tokens = split_shell_args(exec_line);
    if let Some(a) = extra_args.filter(|s| !s.trim().is_empty()) {
        tokens.extend(split_shell_args(a));
    }
    if tokens.is_empty() {
        return Err(AppError::Platform("Empty command".to_string()));
    }

    // Handle leading `env KEY=VAL ... <bin>` patterns common in .desktop files
    let mut env_pairs: Vec<(String, String)> = Vec::new();
    let mut idx = 0;
    if tokens.first().map(|s| s.as_str()) == Some("env") {
        idx = 1;
        while idx < tokens.len() {
            if let Some((k, v)) = tokens[idx].split_once('=') {
                if !k.is_empty() && !k.starts_with('-') {
                    env_pairs.push((k.to_string(), v.to_string()));
                    idx += 1;
                    continue;
                }
            }
            break;
        }
    }

    if idx >= tokens.len() {
        return Err(AppError::Platform(format!(
            "No executable found in command '{exec_line}'"
        )));
    }

    let runtime_prefixes = collect_runtime_prefixes();
    let raw_program = &tokens[idx];
    let resolved_program = resolve_executable(raw_program, &[])
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| raw_program.clone());
    let target_prefix = find_owning_prefix(Path::new(&resolved_program), &runtime_prefixes).cloned();

    let mut cmd = Command::new(&resolved_program);
    apply_launch_env_for_target(&mut cmd, target_prefix.as_deref());
    cmd.args(&tokens[idx + 1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (k, v) in env_pairs {
        cmd.env(k, v);
    }
    if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty()) {
        cmd.current_dir(wd);
    }
    cmd.spawn()
        .map_err(|e| AppError::Platform(format!("Failed to launch '{raw_program}': {e}")))?;
    Ok(())
}

fn launch_in_terminal(command: &str, working_dir: Option<&str>) -> Result<(), AppError> {
    let candidates: &[(&str, &[&str])] = &[
        ("xdg-terminal-exec", &["--", "sh", "-c"]),
        ("x-terminal-emulator", &["-e", "sh", "-c"]),
        ("gnome-terminal", &["--", "sh", "-c"]),
        ("konsole", &["-e", "sh", "-c"]),
        ("xfce4-terminal", &["-x", "sh", "-c"]),
        ("alacritty", &["-e", "sh", "-c"]),
        ("kitty", &["sh", "-c"]),
        ("foot", &["sh", "-c"]),
        ("tilix", &["-e", "sh", "-c"]),
        ("xterm", &["-e", "sh", "-c"]),
    ];

    let runtime_prefixes = collect_runtime_prefixes();
    for (term, prefix) in candidates {
        let Some(term_bin) = resolve_executable(term, &[]) else {
            continue;
        };
        let target_prefix = find_owning_prefix(&term_bin, &runtime_prefixes).cloned();
        let mut cmd = Command::new(&term_bin);
        apply_launch_env_for_target(&mut cmd, target_prefix.as_deref());
        cmd.args(*prefix)
            .arg(command)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(wd) = working_dir.filter(|s| !s.trim().is_empty()) {
            cmd.current_dir(wd);
        }
        if cmd.spawn().is_ok() {
            return Ok(());
        }
    }

    Err(AppError::Platform(
        "No supported terminal emulator found to launch terminal application".to_string(),
    ))
}

fn try_command_chain(candidates: &[(&str, &[&str])], action: &str) -> Result<(), AppError> {
    let self_prefix = detect_self_runtime_prefix();
    let runtime_prefixes = collect_runtime_prefixes();
    let mut last_err = String::new();
    for (bin, args) in candidates {
        let Some(resolved) = resolve_host_executable(bin, self_prefix.as_deref()) else {
            continue;
        };
        let target_prefix = find_owning_prefix(&resolved, &runtime_prefixes).cloned();
        // Screen lockers like swaylock/hyprlock block until unlocked — spawn detached
        if *bin == "swaylock" || *bin == "hyprlock" {
            let mut cmd = Command::new(&resolved);
            apply_launch_env_for_target(&mut cmd, target_prefix.as_deref());
            match cmd
                .args(*args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(_) => return Ok(()),
                Err(e) => {
                    last_err = format!("{bin}: {e}");
                    continue;
                }
            }
        }
        let mut cmd = Command::new(&resolved);
        apply_launch_env_for_target(&mut cmd, target_prefix.as_deref());
        match cmd.args(*args).output() {
            Ok(out) if out.status.success() => return Ok(()),
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                last_err = if stderr.is_empty() {
                    format!("{bin} exited with {}", out.status)
                } else {
                    format!("{bin}: {stderr}")
                };
            }
            Err(e) => {
                last_err = format!("{bin}: {e}");
            }
        }
    }
    Err(AppError::Platform(if last_err.is_empty() {
        format!("{action} failed: no supported system command available")
    } else {
        format!("{action} failed ({last_err})")
    }))
}

fn empty_xdg_trash_direct() -> Result<(), AppError> {
    let trash_base = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var("HOME").ok().map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or_else(|| AppError::Platform("Cannot resolve XDG Trash directory".to_string()))?
        .join("Trash");

    for sub in ["files", "info"] {
        let dir = trash_base.join(sub);
        if !dir.is_dir() {
            continue;
        }
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let p = entry.path();
            if p.is_dir() && !p.is_symlink() {
                std::fs::remove_dir_all(&p)?;
            } else {
                std::fs::remove_file(&p)?;
            }
        }
    }
    Ok(())
}

fn detect_icon_theme() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let config_home = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(&home).join(".config"));

    // Check GTK3/GTK4 settings.ini
    for gtk in ["gtk-4.0/settings.ini", "gtk-3.0/settings.ini"] {
        let path = config_home.join(gtk);
        if let Ok(content) = std::fs::read_to_string(&path) {
            for line in content.lines() {
                if let Some(val) = line.trim().strip_prefix("gtk-icon-theme-name") {
                    if let Some(theme) = val.trim_start().strip_prefix('=') {
                        let clean = theme.trim().trim_matches('"').trim_matches('\'');
                        if !clean.is_empty() {
                            return Some(clean.to_string());
                        }
                    }
                }
            }
        }
    }

    // Check KDE kdeglobals
    let kde = config_home.join("kdeglobals");
    if let Ok(content) = std::fs::read_to_string(&kde) {
        let mut in_icons = false;
        for line in content.lines() {
            let t = line.trim();
            if t.starts_with('[') {
                in_icons = t == "[Icons]";
                continue;
            }
            if in_icons {
                if let Some(val) = t.strip_prefix("Theme=") {
                    let clean = val.trim();
                    if !clean.is_empty() {
                        return Some(clean.to_string());
                    }
                }
            }
        }
    }

    None
}

fn resolve_and_cache_icon(
    icon_name: &str,
    icon_roots: &[PathBuf],
    active_theme: Option<&str>,
    preferred_prefix: Option<&Path>,
    icon_cache_dir: &Path,
) -> Option<String> {
    let icon_name = icon_name.trim();
    if icon_name.is_empty() {
        return None;
    }

    // 1. Absolute path icon (check runtime/mounted prefix first when applicable)
    let direct_path = Path::new(icon_name);
    if direct_path.is_absolute() {
        if let Some(prefix) = preferred_prefix {
            if let Some(mapped) =
                remap_absolute_path_in_prefix(icon_name, prefix, true, |p| p.is_file())
            {
                return cache_icon_file(&mapped, icon_cache_dir);
            }
        } else if direct_path.is_file() {
            return cache_icon_file(direct_path, icon_cache_dir);
        }
    }

    // 2. Freedesktop theme lookup
    let mut themes: Vec<&str> = Vec::new();
    if let Some(t) = active_theme {
        themes.push(t);
    }
    for fallback_theme in ["hicolor", "Adwaita", "Yaru", "breeze", "Papirus"] {
        if !themes.iter().any(|t| t.eq_ignore_ascii_case(fallback_theme)) {
            themes.push(fallback_theme);
        }
    }

    const SIZES: &[&str] = &[
        "128x128",
        "64x64",
        "scalable",
        "256x256",
        "96x96",
        "48x48",
        "32x32",
        "512x512",
    ];
    const CATEGORIES: &[&str] = &["apps", "categories", "places", "mimetypes", "devices", "actions"];
    const EXTS: &[&str] = &["png", "svg", "webp"];

    // Strip known extension if author wrote `Icon=foo.png`
    let stem = icon_name
        .strip_suffix(".png")
        .or_else(|| icon_name.strip_suffix(".svg"))
        .or_else(|| icon_name.strip_suffix(".xpm"))
        .unwrap_or(icon_name);

    for root in icon_roots {
        if root.ends_with("pixmaps") {
            for ext in EXTS {
                let candidate = root.join(format!("{stem}.{ext}"));
                if candidate.is_file() {
                    return cache_icon_file(&candidate, icon_cache_dir);
                }
            }
            let exact = root.join(icon_name);
            if exact.is_file() {
                return cache_icon_file(&exact, icon_cache_dir);
            }
            continue;
        }

        for theme in &themes {
            let theme_dir = root.join(theme);
            if !theme_dir.is_dir() {
                continue;
            }
            for size in SIZES {
                for cat in CATEGORIES {
                    let base = theme_dir.join(size).join(cat);
                    if !base.is_dir() {
                        continue;
                    }
                    for ext in EXTS {
                        let candidate = base.join(format!("{stem}.{ext}"));
                        if candidate.is_file() {
                            return cache_icon_file(&candidate, icon_cache_dir);
                        }
                    }
                }
            }
            // Some themes use `<theme>/apps/<size>/<name>.svg` layout (e.g. Breeze)
            for cat in ["apps", "places"] {
                for size in ["64", "48", "32", "scalable"] {
                    let base = theme_dir.join(cat).join(size);
                    if !base.is_dir() {
                        continue;
                    }
                    for ext in EXTS {
                        let candidate = base.join(format!("{stem}.{ext}"));
                        if candidate.is_file() {
                            return cache_icon_file(&candidate, icon_cache_dir);
                        }
                    }
                }
            }
        }

        // Direct fallback for icons placed at the root of an icons dir (e.g. ~/.local/share/icons/app.png)
        for ext in EXTS {
            let candidate = root.join(format!("{stem}.{ext}"));
            if candidate.is_file() {
                return cache_icon_file(&candidate, icon_cache_dir);
            }
        }
    }

    None
}

fn cache_icon_file(source_path: &Path, icon_cache_dir: &Path) -> Option<String> {
    let ext = source_path
        .extension()
        .and_then(OsStr::to_str)
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "png" | "svg" | "webp" | "jpg" | "jpeg" | "ico") {
        return None;
    }

    let mut hasher = Sha256::new();
    hasher.update(source_path.to_string_lossy().as_bytes());
    let hash = hex::encode(hasher.finalize());
    let out_path = icon_cache_dir.join(format!("{}.{ext}", &hash[..20]));
    if out_path.exists() {
        return Some(out_path.to_string_lossy().to_string());
    }
    if std::fs::copy(source_path, &out_path).is_ok() {
        Some(out_path.to_string_lossy().to_string())
    } else {
        None
    }
}

fn is_executable_file(path: &Path) -> bool {
    path.is_file()
        && std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

fn resolve_executable(bin: &str, extra_bin_dirs: &[PathBuf]) -> Option<PathBuf> {
    let trimmed = bin.trim();
    if trimmed.is_empty() {
        return None;
    }
    let p = Path::new(trimmed);
    if p.components().count() > 1 {
        return is_executable_file(p).then(|| p.to_path_buf());
    }

    for dir in extra_bin_dirs {
        let candidate = dir.join(trimmed);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for dir in path_var.split(':').filter(|s| !s.trim().is_empty()) {
            let candidate = Path::new(dir).join(trimmed);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }

    if let Ok(home) = std::env::var("HOME") {
        let user_bin = Path::new(&home).join(".local/bin").join(trimmed);
        if is_executable_file(&user_bin) {
            return Some(user_bin);
        }
    }

    for dir in HOST_FALLBACK_BIN_DIRS {
        let candidate = Path::new(dir).join(trimmed);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }

    None
}

/// Resolve a system command preferring host binaries over copies inside `self_prefix`,
/// falling back to normal PATH resolution if the command only exists inside the runtime.
fn resolve_host_executable(bin: &str, self_prefix: Option<&Path>) -> Option<PathBuf> {
    let trimmed = bin.trim();
    if trimmed.is_empty() {
        return None;
    }
    let p = Path::new(trimmed);
    if p.components().count() > 1 {
        return is_executable_file(p).then(|| p.to_path_buf());
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for dir in path_var.split(':').filter(|s| !s.trim().is_empty()) {
            let dir_path = Path::new(dir);
            if let Some(sp) = self_prefix {
                if dir_path.starts_with(sp) {
                    continue;
                }
            }
            let candidate = dir_path.join(trimmed);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }

    for dir in HOST_FALLBACK_BIN_DIRS {
        let candidate = Path::new(dir).join(trimmed);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }

    resolve_executable(trimmed, &[])
}

fn try_exec_exists(try_exec: &str, origin: &DesktopOrigin) -> bool {
    let trimmed = try_exec.trim();
    if trimmed.is_empty() {
        return false;
    }
    match origin {
        DesktopOrigin::RuntimePrefix(prefix) => {
            if trimmed.starts_with('/') {
                remap_absolute_path_in_prefix(trimmed, prefix, true, is_executable_file).is_some()
            } else {
                let extra = collect_prefix_bin_dirs(prefix, |p| p.is_dir());
                resolve_executable(trimmed, &extra).is_some()
            }
        }
        DesktopOrigin::MountedHost(host_root) => {
            if trimmed.starts_with('/') {
                remap_absolute_path_in_prefix(trimmed, host_root, true, is_executable_file)
                    .is_some()
            } else {
                let extra = collect_prefix_bin_dirs(host_root, |p| p.is_dir());
                resolve_executable(trimmed, &extra).is_some()
            }
        }
        DesktopOrigin::Host => resolve_executable(trimmed, &[]).is_some(),
    }
}

fn exec_binary_available_locally(exec_line: &str) -> bool {
    let tokens = split_shell_args(exec_line);
    let mut idx = 0;
    if tokens.first().map(|s| s.as_str()) == Some("env") {
        idx = 1;
        while idx < tokens.len() {
            if let Some((k, _)) = tokens[idx].split_once('=') {
                if !k.is_empty() && !k.starts_with('-') {
                    idx += 1;
                    continue;
                }
            }
            break;
        }
    }
    tokens
        .get(idx)
        .map(|prog| resolve_executable(prog, &[]).is_some())
        .unwrap_or(false)
}

fn clean_desktop_exec(raw: &str) -> String {
    let tokens = split_shell_args(raw);
    let mut cleaned = Vec::new();
    for token in tokens {
        // Strip XDG Desktop Entry field codes (%f, %F, %u, %U, %d, %D, %n, %N, %i, %c, %k, %v, %m)
        if token.len() == 2 && token.starts_with('%') {
            let code = token.as_bytes()[1];
            if matches!(
                code,
                b'f' | b'F' | b'u' | b'U' | b'd' | b'D' | b'n' | b'N' | b'i' | b'c' | b'k' | b'v' | b'm'
            ) {
                continue;
            }
        }
        let unescaped = token.replace("%%", "%");
        if unescaped.contains(char::is_whitespace) {
            cleaned.push(format!("\"{}\"", unescaped.replace('"', "\\\"")));
        } else {
            cleaned.push(unescaped);
        }
    }
    cleaned.join(" ")
}

fn parse_desktop_entry(content: &str) -> Option<ParsedDesktopEntry> {
    let mut in_entry = false;
    let mut entry_type: Option<String> = None;
    let mut name: Option<String> = None;
    let mut name_zh_cn: Option<String> = None;
    let mut name_zh: Option<String> = None;
    let mut generic_name: Option<String> = None;
    let mut generic_zh: Option<String> = None;
    let mut keywords: Vec<String> = Vec::new();
    let mut exec: Option<String> = None;
    let mut try_exec: Option<String> = None;
    let mut path: Option<String> = None;
    let mut icon: Option<String> = None;
    let mut terminal = false;
    let mut no_display = false;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "Type" => entry_type = Some(val.to_string()),
            "Name" if name.is_none() => name = Some(val.to_string()),
            "Name[zh_CN]" => name_zh_cn = Some(val.to_string()),
            "Name[zh]" | "Name[zh_Hans]" if name_zh.is_none() => name_zh = Some(val.to_string()),
            "GenericName" if generic_name.is_none() => generic_name = Some(val.to_string()),
            "GenericName[zh_CN]" => generic_zh = Some(val.to_string()),
            "Keywords" | "Keywords[zh_CN]" | "Keywords[zh]" => {
                for kw in val.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                    if !keywords.iter().any(|k| k.eq_ignore_ascii_case(kw)) {
                        keywords.push(kw.to_string());
                    }
                }
            }
            "Exec" => {
                let cleaned = clean_desktop_exec(val);
                if !cleaned.is_empty() {
                    exec = Some(cleaned);
                }
            }
            "TryExec" if !val.is_empty() => try_exec = Some(val.to_string()),
            "Path" if !val.is_empty() => path = Some(val.to_string()),
            "Icon" if !val.is_empty() => icon = Some(val.to_string()),
            "Terminal" => terminal = val.eq_ignore_ascii_case("true"),
            "NoDisplay" | "Hidden" => {
                if val.eq_ignore_ascii_case("true") {
                    no_display = true;
                }
            }
            _ => {}
        }
    }

    if no_display {
        return None;
    }
    if entry_type.as_deref().unwrap_or("Application") != "Application" {
        return None;
    }

    Some(ParsedDesktopEntry {
        name: name?,
        localized_name: name_zh_cn.or(name_zh),
        generic_name: generic_zh.or(generic_name),
        keywords,
        exec: exec?,
        try_exec,
        path,
        icon,
        terminal,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_localized_desktop_entry_and_strips_field_codes() {
        let sample = r#"
[Desktop Entry]
Type=Application
Name=Visual Studio Code
Name[zh_CN]=VS Code 编辑器
GenericName=Code Editor
Keywords=vscode;editor;ide;
Exec=/usr/share/code/code --unity-launch %F
Icon=vscode
Path=/home/user
Terminal=false

[Desktop Action new-empty-window]
Name=New Empty Window
Exec=/usr/share/code/code --new-window %F
"#;
        let parsed = parse_desktop_entry(sample).expect("should parse valid desktop entry");
        assert_eq!(parsed.name, "Visual Studio Code");
        assert_eq!(parsed.localized_name.as_deref(), Some("VS Code 编辑器"));
        assert_eq!(parsed.exec, "/usr/share/code/code --unity-launch");
        assert_eq!(parsed.icon.as_deref(), Some("vscode"));
        assert_eq!(parsed.path.as_deref(), Some("/home/user"));
        assert!(!parsed.terminal);
        assert!(parsed.keywords.contains(&"vscode".to_string()));
    }

    #[test]
    fn skips_nodisplay_and_non_application_entries() {
        let hidden = "[Desktop Entry]\nType=Application\nName=Helper\nExec=/bin/true\nNoDisplay=true\n";
        assert!(parse_desktop_entry(hidden).is_none());

        let link = "[Desktop Entry]\nType=Link\nName=Docs\nURL=https://example.com\n";
        assert!(parse_desktop_entry(link).is_none());
    }
}
