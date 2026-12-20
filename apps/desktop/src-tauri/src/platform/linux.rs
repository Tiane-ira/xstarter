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
use crate::platform::{make_entry_id, split_shell_args, PlatformAdapter};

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
        let app_dirs = collect_xdg_application_dirs();
        let icon_roots = collect_xdg_icon_roots();
        let active_theme = detect_icon_theme();

        let mut results = Vec::new();
        let mut seen_desktop_ids: HashSet<String> = HashSet::new();
        let mut seen_names: HashSet<String> = HashSet::new();
        let mut icon_lookup_cache: HashMap<String, Option<String>> = HashMap::new();

        for base_dir in app_dirs {
            if !base_dir.exists() {
                continue;
            }
            for entry in WalkDir::new(&base_dir).max_depth(3).into_iter().flatten() {
                let path = entry.path();
                if !path.is_file() || path.extension().and_then(OsStr::to_str) != Some("desktop") {
                    continue;
                }

                // Per XDG Desktop Entry spec: desktop-file ID is relative path with '/' -> '-'
                let desktop_id = path
                    .strip_prefix(&base_dir)
                    .ok()
                    .map(|rel| rel.to_string_lossy().replace('/', "-"))
                    .unwrap_or_else(|| path.to_string_lossy().to_string());

                // Higher-priority XDG dirs override lower-priority entries with the same desktop ID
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
                    if !executable_exists(try_exec) {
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
                    if let Some(cached) = icon_lookup_cache.get(icon_name) {
                        return cached.clone();
                    }
                    let resolved = resolve_and_cache_icon(
                        icon_name,
                        &icon_roots,
                        active_theme.as_deref(),
                        icon_cache_dir,
                    );
                    icon_lookup_cache.insert(icon_name.to_string(), resolved.clone());
                    resolved
                });

                let exec_path = if parsed.terminal {
                    format!("{TERMINAL_EXEC_PREFIX}{}", parsed.exec)
                } else {
                    parsed.exec
                };

                results.push(AppEntry {
                    id: make_entry_id("linux", &desktop_id),
                    name: display_name,
                    keywords: kw_parts.join(" "),
                    exec_path,
                    args: None,
                    working_dir: parsed.path,
                    icon_path,
                    source: "start_menu".to_string(),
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
        let icon_roots = collect_xdg_icon_roots();
        let active_theme = detect_icon_theme();
        let mut results = Vec::new();

        for entry in WalkDir::new(dir).max_depth(3).into_iter().flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let ext = path.extension().and_then(OsStr::to_str).unwrap_or("");
            let ext_lower = ext.to_ascii_lowercase();

            if ext_lower == "desktop" {
                if let Ok(content) = std::fs::read_to_string(path) {
                    if let Some(parsed) = parse_desktop_entry(&content) {
                        let display_name = parsed
                            .localized_name
                            .clone()
                            .unwrap_or_else(|| parsed.name.clone());
                        let icon_path = parsed.icon.as_deref().and_then(|ic| {
                            resolve_and_cache_icon(
                                ic,
                                &icon_roots,
                                active_theme.as_deref(),
                                icon_cache_dir,
                            )
                        });
                        let exec_path = if parsed.terminal {
                            format!("{TERMINAL_EXEC_PREFIX}{}", parsed.exec)
                        } else {
                            parsed.exec
                        };
                        results.push(AppEntry {
                            id: make_entry_id("custom", &path.to_string_lossy()),
                            name: display_name,
                            keywords: parsed.keywords.join(" "),
                            exec_path,
                            args: None,
                            working_dir: parsed
                                .path
                                .or_else(|| path.parent().map(|p| p.to_string_lossy().to_string())),
                            icon_path,
                            source: "custom_dir".to_string(),
                            updated_at: now,
                        });
                    }
                }
                continue;
            }

            let is_known_ext = matches!(ext_lower.as_str(), "sh" | "bash" | "zsh" | "appimage");
            let is_executable = std::fs::metadata(path)
                .map(|m| m.permissions().mode() & 0o111 != 0)
                .unwrap_or(false);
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
                args: None,
                working_dir: path.parent().map(|p| p.to_string_lossy().to_string()),
                icon_path,
                source: "custom_dir".to_string(),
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
                    let wd = working_dir.or(parsed.path.as_deref());
                    if parsed.terminal {
                        return launch_in_terminal(&parsed.exec, wd);
                    }
                    return spawn_parsed_command(&parsed.exec, args, wd);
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
            let mut cmd = Command::new(shell);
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
            let icon_roots = collect_xdg_icon_roots();
            let active_theme = detect_icon_theme();
            return resolve_and_cache_icon(
                &icon_name,
                &icon_roots,
                active_theme.as_deref(),
                icon_cache_dir,
            );
        }
        None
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

    let program = &tokens[idx];
    let mut cmd = Command::new(program);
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
        .map_err(|e| AppError::Platform(format!("Failed to launch '{program}': {e}")))?;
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

    for (term, prefix) in candidates {
        if !executable_exists(term) {
            continue;
        }
        let mut cmd = Command::new(term);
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
    let mut last_err = String::new();
    for (bin, args) in candidates {
        if !executable_exists(bin) {
            continue;
        }
        // Screen lockers like swaylock/hyprlock block until unlocked — spawn detached
        if *bin == "swaylock" || *bin == "hyprlock" {
            match Command::new(bin)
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
        match Command::new(bin).args(*args).output() {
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

fn collect_xdg_application_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !dirs.iter().any(|existing: &PathBuf| existing == &p) {
            dirs.push(p);
        }
    };

    if let Ok(xdg_home) = std::env::var("XDG_DATA_HOME") {
        if !xdg_home.trim().is_empty() {
            push_unique(PathBuf::from(xdg_home).join("applications"));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let home_path = PathBuf::from(&home);
        push_unique(home_path.join(".local/share/applications"));
        push_unique(home_path.join(".local/share/flatpak/exports/share/applications"));
    }

    if let Ok(xdg_dirs) = std::env::var("XDG_DATA_DIRS") {
        for raw in xdg_dirs.split(':').filter(|s| !s.trim().is_empty()) {
            push_unique(PathBuf::from(raw).join("applications"));
        }
    }

    // Explicit fallbacks for standard, Flatpak, and Snap installs
    for fallback in [
        "/usr/local/share/applications",
        "/usr/share/applications",
        "/var/lib/flatpak/exports/share/applications",
        "/var/lib/snapd/desktop/applications",
    ] {
        push_unique(PathBuf::from(fallback));
    }

    dirs
}

fn collect_xdg_icon_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if p.is_dir() && !roots.iter().any(|existing: &PathBuf| existing == &p) {
            roots.push(p);
        }
    };

    if let Ok(xdg_home) = std::env::var("XDG_DATA_HOME") {
        if !xdg_home.trim().is_empty() {
            push_unique(PathBuf::from(xdg_home).join("icons"));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let hp = PathBuf::from(&home);
        push_unique(hp.join(".local/share/icons"));
        push_unique(hp.join(".icons"));
        push_unique(hp.join(".local/share/flatpak/exports/share/icons"));
    }
    if let Ok(xdg_dirs) = std::env::var("XDG_DATA_DIRS") {
        for raw in xdg_dirs.split(':').filter(|s| !s.trim().is_empty()) {
            push_unique(PathBuf::from(raw).join("icons"));
        }
    }
    for fallback in [
        "/var/lib/flatpak/exports/share/icons",
        "/usr/local/share/icons",
        "/usr/share/icons",
        "/usr/share/pixmaps",
    ] {
        push_unique(PathBuf::from(fallback));
    }
    roots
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
    icon_cache_dir: &Path,
) -> Option<String> {
    let icon_name = icon_name.trim();
    if icon_name.is_empty() {
        return None;
    }

    // 1. Absolute path icon
    let direct_path = Path::new(icon_name);
    if direct_path.is_absolute() && direct_path.is_file() {
        return cache_icon_file(direct_path, icon_cache_dir);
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

fn executable_exists(bin: &str) -> bool {
    let trimmed = bin.trim();
    if trimmed.is_empty() {
        return false;
    }
    let p = Path::new(trimmed);
    if p.components().count() > 1 {
        return p.is_file()
            && std::fs::metadata(p)
                .map(|m| m.permissions().mode() & 0o111 != 0)
                .unwrap_or(false);
    }
    let Ok(path_var) = std::env::var("PATH") else {
        return false;
    };
    for dir in path_var.split(':') {
        let candidate = Path::new(dir).join(trimmed);
        if candidate.is_file()
            && std::fs::metadata(&candidate)
                .map(|m| m.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        {
            return true;
        }
    }
    false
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
