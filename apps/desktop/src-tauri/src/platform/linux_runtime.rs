use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::platform::split_shell_args;

/// Explicit environment variables that can point to a user-space runtime prefix
/// (e.g. `apt-local` installing packages into `~/runtime` or `~/.local/runtime`).
const SELF_RUNTIME_ENV_VARS: &[&str] = &["XSTARTER_RUNTIME_ROOT"];
const EXTRA_RUNTIME_ENV_VARS: &[&str] = &[
    "XSTARTER_RUNTIME_ROOT",
    "APT_LOCAL_ROOT",
    "APT_LOCAL_DIR",
    "RUNTIME_ROOT",
    "RUNTIME_DIR",
];

/// Standard host binary directories used as fallbacks when `xstarter` runs with
/// a stripped or runtime-only `PATH`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const HOST_FALLBACK_BIN_DIRS: &[&str] = &[
    "/usr/local/sbin",
    "/usr/local/bin",
    "/usr/sbin",
    "/usr/bin",
    "/sbin",
    "/bin",
    "/usr/games",
    "/snap/bin",
];

/// Colon-separated env vars whose entries pointing inside xstarter's own runtime
/// prefix must be stripped when spawning host applications or system tools.
const RUNTIME_COLON_LIST_VARS: &[&str] = &[
    "LD_LIBRARY_PATH",
    "XDG_DATA_DIRS",
    "GI_TYPELIB_PATH",
    "GTK_PATH",
    "QT_PLUGIN_PATH",
    "QML2_IMPORT_PATH",
    "GST_PLUGIN_PATH",
    "GST_PLUGIN_SYSTEM_PATH",
    "PERL5LIB",
    "PYTHONPATH",
    "PKG_CONFIG_PATH",
];

/// Single-path or colon-list env vars that often point into a user-space runtime
/// and break host GTK/Qt/GIO/WebKit binaries if leaked across the boundary.
const RUNTIME_SCOPED_PATH_VARS: &[&str] = &[
    "GIO_EXTRA_MODULES",
    "GIO_MODULE_DIR",
    "GTK_EXE_PREFIX",
    "GTK_DATA_PREFIX",
    "GTK_IM_MODULE_FILE",
    "GDK_PIXBUF_MODULE_FILE",
    "GDK_PIXBUF_MODULEDIR",
    "GSETTINGS_SCHEMA_DIR",
    "QT_QPA_PLATFORM_PLUGIN_PATH",
    "WEBKIT_EXEC_PATH",
];

/// Relative subdirectories inside a runtime prefix where packaged executables live.
const PREFIX_BIN_SUBDIRS: &[&str] = &["usr/local/bin", "usr/bin", "bin", "usr/games"];

/// Relative subdirectories inside a runtime prefix where `.desktop` files live.
const PREFIX_APP_SUBDIRS: &[&str] = &[
    "usr/local/share/applications",
    "usr/share/applications",
    "share/applications",
];

/// Relative subdirectories inside a runtime prefix where icons/pixmaps live.
const PREFIX_ICON_SUBDIRS: &[&str] = &[
    "usr/local/share/icons",
    "usr/share/icons",
    "share/icons",
    "usr/local/share/pixmaps",
    "usr/share/pixmaps",
    "share/pixmaps",
];

/// Relative subdirectories inside a runtime prefix where shared libraries live.
const PREFIX_LIB_SUBDIRS: &[&str] = &[
    "usr/local/lib",
    "usr/lib/x86_64-linux-gnu",
    "usr/lib/aarch64-linux-gnu",
    "usr/lib",
    "lib/x86_64-linux-gnu",
    "lib/aarch64-linux-gnu",
    "lib",
    "lib64",
];

/// Origin of a scanned `.desktop` application directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesktopOrigin {
    /// A detected user-space runtime prefix (e.g. `~/runtime`).
    RuntimePrefix(PathBuf),
    /// Standard host or XDG user directory.
    Host,
    /// Host root mounted inside a user-space sandbox/container (e.g. `/run/host`).
    MountedHost(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppScanDir {
    pub dir: PathBuf,
    pub origin: DesktopOrigin,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchEnvPlan {
    pub set: Vec<(String, String)>,
    pub remove: Vec<String>,
}

/// Normalize a POSIX path string for consistent prefix comparison across platforms
/// (including Windows unit tests where `Path::join` may introduce backslashes).
fn normalize_posix(p: &Path) -> String {
    let raw = p.to_string_lossy().replace('\\', "/");
    if raw == "/" {
        return "/".to_string();
    }
    raw.trim_end_matches('/').to_string()
}

fn path_starts_with_posix(path: &Path, prefix: &Path) -> bool {
    let p = normalize_posix(path);
    let pre = normalize_posix(prefix);
    if pre.is_empty() || pre == "/" {
        return p.starts_with('/');
    }
    p == pre || p.starts_with(&format!("{pre}/"))
}

fn strip_leading_slash(s: &str) -> &str {
    s.trim_start_matches('/')
}

fn join_posix(prefix: &Path, rel: &str) -> PathBuf {
    let base = normalize_posix(prefix);
    let clean_rel = strip_leading_slash(rel);
    if clean_rel.is_empty() {
        PathBuf::from(base)
    } else if base == "/" {
        PathBuf::from(format!("/{clean_rel}"))
    } else {
        PathBuf::from(format!("{base}/{clean_rel}"))
    }
}

/// Returns true if `path` is a standard OS system root rather than a user-space runtime prefix.
pub fn is_system_prefix(path: &Path) -> bool {
    let norm = normalize_posix(path);
    matches!(
        norm.as_str(),
        "" | "/"
            | "/usr"
            | "/usr/local"
            | "/opt"
            | "/var"
            | "/etc"
            | "/bin"
            | "/sbin"
            | "/lib"
            | "/lib64"
            | "/run"
            | "/run/host"
            | "/run/host/usr"
            | "/run/host/usr/local"
            | "/var/run/host"
            | "/var/run/host/usr"
            | "/var/run/host/usr/local"
    ) || norm.starts_with("/run/user/")
}

/// Infer a user-space runtime prefix from a directory path found in `PATH`, `XDG_DATA_DIRS`,
/// `LD_LIBRARY_PATH`, or the parent directory of an executable.
pub fn infer_prefix_from_dir(dir: &Path) -> Option<PathBuf> {
    let norm = normalize_posix(dir);
    if !norm.starts_with('/') {
        return None;
    }

    const SUFFIXES: &[&str] = &[
        "/usr/local/share/applications",
        "/usr/share/applications",
        "/share/applications",
        "/usr/local/share/icons",
        "/usr/share/icons",
        "/share/icons",
        "/usr/local/share/pixmaps",
        "/usr/share/pixmaps",
        "/share/pixmaps",
        "/usr/local/share",
        "/usr/share",
        "/share",
        "/usr/local/bin",
        "/usr/local/sbin",
        "/usr/bin",
        "/usr/sbin",
        "/usr/games",
        "/bin",
        "/usr/local/lib",
        "/usr/lib",
        "/lib64",
        "/lib",
    ];

    for suffix in SUFFIXES {
        if let Some(stripped) = norm.strip_suffix(suffix) {
            let candidate = if stripped.is_empty() {
                PathBuf::from("/")
            } else {
                PathBuf::from(stripped)
            };
            return (!is_system_prefix(&candidate)).then_some(candidate);
        }
    }

    // Handle multiarch library dirs such as `<prefix>/usr/lib/x86_64-linux-gnu`
    if let Some((parent, _last)) = norm.rsplit_once('/') {
        for lib_suffix in ["/usr/local/lib", "/usr/lib", "/lib"] {
            if let Some(stripped) = parent.strip_suffix(lib_suffix) {
                let candidate = if stripped.is_empty() {
                    PathBuf::from("/")
                } else {
                    PathBuf::from(stripped)
                };
                return (!is_system_prefix(&candidate)).then_some(candidate);
            }
        }
    }

    None
}

/// Infer the user-space runtime prefix that owns an executable path (e.g.
/// `~/runtime/usr/bin/xstarter` -> `Some("~/runtime")`, `/usr/bin/xstarter` -> `None`).
pub fn infer_prefix_from_exe(exe: &Path) -> Option<PathBuf> {
    let norm = normalize_posix(exe);
    let (parent, _) = norm.rsplit_once('/')?;
    if let Some(prefix) = infer_prefix_from_dir(Path::new(parent)) {
        return Some(prefix);
    }

    // Support `<prefix>/opt/<app>/<bin>` layouts only if `<prefix>` is non-system
    if let Some((before_opt, _)) = parent.split_once("/opt/") {
        if !before_opt.is_empty() {
            let candidate = PathBuf::from(before_opt);
            if !is_system_prefix(&candidate) {
                return Some(candidate);
            }
        }
    }

    None
}

/// Check if a candidate directory looks like an actual FHS-like user-space runtime root.
fn looks_like_runtime_root<F: Fn(&Path) -> bool>(prefix: &Path, is_dir: &F) -> bool {
    if is_system_prefix(prefix) || !is_dir(prefix) {
        return false;
    }
    const MARKERS: &[&str] = &[
        "usr/share/applications",
        "usr/local/share/applications",
        "share/applications",
        "usr/share/icons",
        "usr/bin",
        "usr/lib",
        "usr/local/bin",
    ];
    MARKERS.iter().any(|m| is_dir(&join_posix(prefix, m)))
}

/// Detect whether `xstarter` itself is running from a user-space runtime prefix.
pub fn detect_self_runtime_prefix_with<E, F>(
    current_exe: Option<&Path>,
    get_env: E,
    is_dir: F,
) -> Option<PathBuf>
where
    E: Fn(&str) -> Option<String>,
    F: Fn(&Path) -> bool,
{
    for key in SELF_RUNTIME_ENV_VARS {
        if let Some(val) = get_env(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                if !is_system_prefix(&p) && is_dir(&p) {
                    return Some(p);
                }
            }
        }
    }

    if let Some(exe) = current_exe {
        if let Some(prefix) = infer_prefix_from_exe(exe) {
            if is_dir(&prefix) {
                return Some(prefix);
            }
        }
        // Fallback: check if `current_exe` sits inside any explicitly configured runtime env dir
        for key in EXTRA_RUNTIME_ENV_VARS {
            if let Some(val) = get_env(key) {
                for raw in val.split(':').map(str::trim).filter(|s| !s.is_empty()) {
                    let p = PathBuf::from(raw);
                    if !is_system_prefix(&p) && is_dir(&p) && path_starts_with_posix(exe, &p) {
                        return Some(p);
                    }
                }
            }
        }
    }

    None
}

/// Auto-detect all user-space runtime prefixes from:
/// 1. `xstarter`'s own executable prefix
/// 2. Explicit runtime env vars (`APT_LOCAL_ROOT`, `RUNTIME_ROOT`, etc.)
/// 3. Conventional user-space directories (`~/runtime`, `~/.local/runtime`, `~/.local/apt-local`, ...)
/// 4. Prefixes inferred from `XDG_DATA_DIRS`, `PATH`, and `LD_LIBRARY_PATH`
pub fn collect_runtime_prefixes_with<E, F>(
    current_exe: Option<&Path>,
    get_env: E,
    is_dir: F,
) -> Vec<PathBuf>
where
    E: Fn(&str) -> Option<String>,
    F: Fn(&Path) -> bool,
{
    let mut prefixes: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let xdg_runtime_dir = get_env("XDG_RUNTIME_DIR").map(|s| normalize_posix(Path::new(&s)));

    let mut push_unique = |p: PathBuf, require_markers: bool| {
        let norm = normalize_posix(&p);
        if norm.is_empty() || is_system_prefix(&p) {
            return;
        }
        if xdg_runtime_dir.as_deref() == Some(norm.as_str()) {
            return;
        }
        if !is_dir(&p) {
            return;
        }
        if require_markers && !looks_like_runtime_root(&p, &is_dir) {
            return;
        }
        if seen.insert(norm) {
            prefixes.push(p);
        }
    };

    // 1. Self runtime prefix (if xstarter itself lives in a user-space runtime)
    if let Some(self_prefix) = detect_self_runtime_prefix_with(current_exe, &get_env, &is_dir) {
        push_unique(self_prefix, false);
    }

    // 2. Explicit runtime env vars
    for key in EXTRA_RUNTIME_ENV_VARS {
        if let Some(val) = get_env(key) {
            for raw in val.split(':').map(str::trim).filter(|s| !s.is_empty()) {
                push_unique(PathBuf::from(raw), false);
            }
        }
    }

    // 3. Conventional user-space runtime paths under $HOME
    if let Some(home) = get_env("HOME").filter(|s| !s.trim().is_empty()) {
        let hp = PathBuf::from(&home);
        for rel in [
            "runtime",
            ".local/runtime",
            ".local/apt-local",
            ".apt-local",
            ".local",
        ] {
            let cand = join_posix(&hp, rel);
            // For `~/.local`, only treat it as an apt-local style prefix if `~/.local/usr` exists
            // (plain `~/.local/share/applications` is already scanned as standard XDG_DATA_HOME).
            if rel == ".local" {
                if is_dir(&join_posix(&cand, "usr")) {
                    push_unique(cand, false);
                }
            } else {
                push_unique(cand, true);
            }
        }
    }

    // 4. Infer from XDG_DATA_DIRS, PATH, LD_LIBRARY_PATH
    for var in ["XDG_DATA_DIRS", "PATH", "LD_LIBRARY_PATH"] {
        if let Some(raw_list) = get_env(var) {
            for entry in raw_list.split(':').map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(inferred) = infer_prefix_from_dir(Path::new(entry)) {
                    // Skip plain ~/.local unless it has an unpacked `usr/` tree
                    if let Some(home) = get_env("HOME").filter(|s| !s.trim().is_empty()) {
                        let dot_local = normalize_posix(&join_posix(Path::new(&home), ".local"));
                        if normalize_posix(&inferred) == dot_local
                            && !is_dir(&join_posix(&inferred, "usr"))
                        {
                            continue;
                        }
                    }
                    push_unique(inferred, true);
                }
            }
        }
    }

    prefixes
}

/// Collect ordered application `.desktop` directories covering:
/// - XDG user dirs (`XDG_DATA_HOME`, `~/.local/share`, user Flatpak)
/// - Auto-detected user-space runtime prefixes (`<prefix>/usr/share/applications`, ...)
/// - `XDG_DATA_DIRS`
/// - Explicit host system dirs (`/usr/local/share/applications`, `/usr/share/applications`, Flatpak, Snap)
/// - Mounted host dirs (`/run/host/...`, `/var/run/host/...`) when running inside a user-space sandbox
pub fn collect_application_dirs_with<E, F>(
    runtime_prefixes: &[PathBuf],
    get_env: E,
    is_dir: F,
) -> Vec<AppScanDir>
where
    E: Fn(&str) -> Option<String>,
    F: Fn(&Path) -> bool,
{
    let mut dirs: Vec<AppScanDir> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push_unique = |dir: PathBuf, origin: DesktopOrigin| {
        let key = normalize_posix(&dir);
        if !key.is_empty() && seen.insert(key) {
            dirs.push(AppScanDir { dir, origin });
        }
    };

    // 1. User XDG dirs
    if let Some(xdg_home) = get_env("XDG_DATA_HOME").filter(|s| !s.trim().is_empty()) {
        push_unique(join_posix(Path::new(&xdg_home), "applications"), DesktopOrigin::Host);
    }
    if let Some(home) = get_env("HOME").filter(|s| !s.trim().is_empty()) {
        let hp = PathBuf::from(&home);
        push_unique(join_posix(&hp, ".local/share/applications"), DesktopOrigin::Host);
        push_unique(
            join_posix(&hp, ".local/share/flatpak/exports/share/applications"),
            DesktopOrigin::Host,
        );
    }

    // 2. Detected user-space runtime prefixes (tagged with RuntimePrefix for path remapping)
    for prefix in runtime_prefixes {
        for sub in PREFIX_APP_SUBDIRS {
            let candidate = join_posix(prefix, sub);
            if is_dir(&candidate) {
                push_unique(candidate, DesktopOrigin::RuntimePrefix(prefix.clone()));
            }
        }
    }

    // 3. XDG_DATA_DIRS (preserve runtime prefix ownership if entry falls inside one)
    if let Some(xdg_dirs) = get_env("XDG_DATA_DIRS") {
        for raw in xdg_dirs.split(':').map(str::trim).filter(|s| !s.is_empty()) {
            let app_dir = join_posix(Path::new(raw), "applications");
            let origin = runtime_prefixes
                .iter()
                .find(|p| path_starts_with_posix(&app_dir, p))
                .map(|p| DesktopOrigin::RuntimePrefix(p.clone()))
                .unwrap_or(DesktopOrigin::Host);
            push_unique(app_dir, origin);
        }
    }

    // 4. Explicit host system application directories (guaranteed even if XDG_DATA_DIRS was overridden)
    for fallback in [
        "/usr/local/share/applications",
        "/usr/share/applications",
        "/usr/share/ubuntu/applications",
        "/usr/share/gnome/applications",
        "/var/lib/flatpak/exports/share/applications",
        "/var/lib/snapd/desktop/applications",
    ] {
        push_unique(PathBuf::from(fallback), DesktopOrigin::Host);
    }

    // 5. Mounted host roots when running in a container/sandbox (Flatpak/distrobox/bwrap)
    for host_root in ["/run/host", "/var/run/host"] {
        let hr = PathBuf::from(host_root);
        if !is_dir(&join_posix(&hr, "usr")) {
            continue;
        }
        for sub in [
            "usr/local/share/applications",
            "usr/share/applications",
            "var/lib/flatpak/exports/share/applications",
            "var/lib/snapd/desktop/applications",
        ] {
            let candidate = join_posix(&hr, sub);
            if is_dir(&candidate) {
                push_unique(candidate, DesktopOrigin::MountedHost(hr.clone()));
            }
        }
    }

    dirs
}

/// Collect ordered icon & pixmap root directories covering user, runtime prefixes, host, and mounted host.
pub fn collect_icon_roots_with<E, F>(
    runtime_prefixes: &[PathBuf],
    get_env: E,
    is_dir: F,
) -> Vec<PathBuf>
where
    E: Fn(&str) -> Option<String>,
    F: Fn(&Path) -> bool,
{
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push_unique = |p: PathBuf| {
        if !is_dir(&p) {
            return;
        }
        let key = normalize_posix(&p);
        if !key.is_empty() && seen.insert(key) {
            roots.push(p);
        }
    };

    if let Some(xdg_home) = get_env("XDG_DATA_HOME").filter(|s| !s.trim().is_empty()) {
        let base = Path::new(&xdg_home);
        push_unique(join_posix(base, "icons"));
        push_unique(join_posix(base, "pixmaps"));
    }
    if let Some(home) = get_env("HOME").filter(|s| !s.trim().is_empty()) {
        let hp = Path::new(&home);
        push_unique(join_posix(hp, ".local/share/icons"));
        push_unique(join_posix(hp, ".local/share/pixmaps"));
        push_unique(join_posix(hp, ".icons"));
        push_unique(join_posix(hp, ".local/share/flatpak/exports/share/icons"));
    }

    for prefix in runtime_prefixes {
        for sub in PREFIX_ICON_SUBDIRS {
            push_unique(join_posix(prefix, sub));
        }
    }

    if let Some(xdg_dirs) = get_env("XDG_DATA_DIRS") {
        for raw in xdg_dirs.split(':').map(str::trim).filter(|s| !s.is_empty()) {
            let base = Path::new(raw);
            push_unique(join_posix(base, "icons"));
            push_unique(join_posix(base, "pixmaps"));
        }
    }

    for fallback in [
        "/var/lib/flatpak/exports/share/icons",
        "/var/lib/snapd/desktop/icons",
        "/usr/local/share/icons",
        "/usr/local/share/pixmaps",
        "/usr/share/icons",
        "/usr/share/pixmaps",
    ] {
        push_unique(PathBuf::from(fallback));
    }

    for host_root in ["/run/host", "/var/run/host"] {
        let hr = Path::new(host_root);
        if !is_dir(&join_posix(hr, "usr")) {
            continue;
        }
        for sub in [
            "var/lib/flatpak/exports/share/icons",
            "usr/local/share/icons",
            "usr/local/share/pixmaps",
            "usr/share/icons",
            "usr/share/pixmaps",
        ] {
            push_unique(join_posix(hr, sub));
        }
    }

    roots
}

/// Find the owning runtime prefix (if any) for a given file/dir path.
pub fn find_owning_prefix<'a>(path: &Path, runtime_prefixes: &'a [PathBuf]) -> Option<&'a PathBuf> {
    // Prefer the longest matching prefix in case prefixes are nested (e.g. ~/.local vs ~/.local/runtime)
    runtime_prefixes
        .iter()
        .filter(|prefix| path_starts_with_posix(path, prefix))
        .max_by_key(|prefix| normalize_posix(prefix).len())
}

/// Remap an absolute path inside a `.desktop` entry (such as `/usr/bin/foo`, `/opt/foo/foo`,
/// or `/usr/share/pixmaps/foo.png`) into a runtime prefix when present there.
pub fn remap_absolute_path_in_prefix<F>(
    raw: &str,
    prefix: &Path,
    prefer_prefix: bool,
    exists: F,
) -> Option<PathBuf>
where
    F: Fn(&Path) -> bool,
{
    let trimmed = raw.trim();
    if !trimmed.starts_with('/') {
        return None;
    }
    let raw_path = Path::new(trimmed);
    if path_starts_with_posix(raw_path, prefix) {
        return exists(raw_path).then(|| raw_path.to_path_buf());
    }
    let prefixed = join_posix(prefix, trimmed);
    if prefer_prefix {
        if exists(&prefixed) {
            return Some(prefixed);
        }
        if exists(raw_path) {
            return Some(raw_path.to_path_buf());
        }
    } else {
        if exists(raw_path) {
            return Some(raw_path.to_path_buf());
        }
        if exists(&prefixed) {
            return Some(prefixed);
        }
    }
    None
}

/// Remap an `Exec=` command string from a `.desktop` file living inside a user-space runtime prefix.
/// - Preserves leading `env KEY=VAL ...` pairs
/// - Remaps absolute executables (`/usr/bin/foo`, `/opt/...`) to `<prefix>/...` if present
/// - Resolves bare command names (`foo`) to `<prefix>/usr/bin/foo` if present inside the prefix
/// - Remaps packaged absolute path arguments (`/usr/...`, `/opt/...`, `/etc/...`, `/lib/...`) when
///   missing on host but present inside `<prefix>`
pub fn remap_desktop_exec_for_prefix<F>(exec_line: &str, prefix: &Path, is_file: F) -> String
where
    F: Fn(&Path) -> bool,
{
    let mut tokens = split_shell_args(exec_line);
    if tokens.is_empty() {
        return exec_line.to_string();
    }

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

    if idx >= tokens.len() {
        return exec_line.to_string();
    }

    // 1. Remap main executable token
    let prog = tokens[idx].clone();
    if prog.starts_with('/') {
        if let Some(mapped) = remap_absolute_path_in_prefix(&prog, prefix, true, &is_file) {
            tokens[idx] = normalize_posix(&mapped);
        }
    } else if !prog.contains('/') {
        for sub in PREFIX_BIN_SUBDIRS {
            let cand = join_posix(&join_posix(prefix, sub), &prog);
            if is_file(&cand) {
                tokens[idx] = normalize_posix(&cand);
                break;
            }
        }
    }

    // 2. Remap packaged resource/script path arguments if missing on host but present in prefix
    for arg in tokens.iter_mut().skip(idx + 1) {
        if matches_packaged_abs_path(arg) {
            if let Some(mapped) = remap_absolute_path_in_prefix(arg, prefix, false, &is_file) {
                *arg = normalize_posix(&mapped);
            }
        }
    }

    format_shell_tokens(&tokens)
}

fn matches_packaged_abs_path(arg: &str) -> bool {
    arg.starts_with("/usr/")
        || arg.starts_with("/opt/")
        || arg.starts_with("/etc/")
        || arg.starts_with("/lib/")
        || arg.starts_with("/var/")
}

fn format_shell_tokens(tokens: &[String]) -> String {
    tokens
        .iter()
        .map(|tok| {
            if tok.contains(char::is_whitespace) {
                format!("\"{}\"", tok.replace('"', "\\\""))
            } else {
                tok.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Collect existing shared library directories inside a runtime prefix.
pub fn collect_prefix_lib_dirs<F: Fn(&Path) -> bool>(prefix: &Path, is_dir: F) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();
    for sub in PREFIX_LIB_SUBDIRS {
        let cand = join_posix(prefix, sub);
        let key = normalize_posix(&cand);
        if is_dir(&cand) && seen.insert(key) {
            dirs.push(cand);
        }
    }
    dirs
}

/// Collect existing executable directories inside a runtime prefix.
pub fn collect_prefix_bin_dirs<F: Fn(&Path) -> bool>(prefix: &Path, is_dir: F) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();
    for sub in PREFIX_BIN_SUBDIRS {
        let cand = join_posix(prefix, sub);
        let key = normalize_posix(&cand);
        if is_dir(&cand) && seen.insert(key) {
            dirs.push(cand);
        }
    }
    dirs
}

/// Remove colon-separated entries that fall under `strip_prefix` and prepend `prepend_dirs`
/// (deduplicated). Returns `None` if the resulting list is empty.
fn rewrite_colon_list(
    current: Option<&str>,
    strip_prefix: Option<&Path>,
    prepend_dirs: &[PathBuf],
    append_fallbacks: &[&str],
) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push = |entry: &str| {
        let clean = entry.trim().trim_end_matches('/');
        let norm = if clean.is_empty() && entry.trim() == "/" {
            "/"
        } else {
            clean
        };
        if norm.is_empty() {
            return;
        }
        if seen.insert(norm.to_string()) {
            out.push(norm.to_string());
        }
    };

    for dir in prepend_dirs {
        push(&normalize_posix(dir));
    }

    if let Some(raw) = current {
        for part in raw.split(':') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(sp) = strip_prefix {
                if path_starts_with_posix(Path::new(trimmed), sp) {
                    continue;
                }
            }
            push(trimmed);
        }
    }

    for fb in append_fallbacks {
        push(fb);
    }

    if out.is_empty() {
        None
    } else {
        Some(out.join(":"))
    }
}

/// Compute environment variable adjustments for spawning a child process from `xstarter`:
/// - When `xstarter` runs inside `self_prefix` and launches a **host** binary (`target_prefix == None`),
///   strips `self_prefix` entries from `LD_LIBRARY_PATH`, `PATH`, `XDG_DATA_DIRS`, GTK/GIO/Qt vars
///   so host apps never crash from runtime library mismatches, and guarantees standard host `PATH` dirs.
/// - When launching a **runtime** app (`target_prefix == Some(tp)`), strips `self_prefix` if different
///   and injects `tp`'s `LD_LIBRARY_PATH`, `PATH`, and `XDG_DATA_DIRS`.
pub fn build_launch_env_plan<E, F>(
    self_prefix: Option<&Path>,
    target_prefix: Option<&Path>,
    get_env: E,
    is_dir: F,
) -> LaunchEnvPlan
where
    E: Fn(&str) -> Option<String>,
    F: Fn(&Path) -> bool,
{
    let mut plan = LaunchEnvPlan::default();

    let same_prefix = match (self_prefix, target_prefix) {
        (Some(sp), Some(tp)) => normalize_posix(sp) == normalize_posix(tp),
        _ => false,
    };

    let strip_self = if same_prefix { None } else { self_prefix };

    // 1. Strip self runtime paths from colon-list and runtime-scoped vars when crossing boundary
    if let Some(sp) = strip_self {
        for var in RUNTIME_COLON_LIST_VARS {
            // LD_LIBRARY_PATH and XDG_DATA_DIRS are finalized below if target_prefix is Some
            if target_prefix.is_some() && (*var == "LD_LIBRARY_PATH" || *var == "XDG_DATA_DIRS") {
                continue;
            }
            if let Some(cur) = get_env(var) {
                let next = rewrite_colon_list(Some(&cur), Some(sp), &[], &[]);
                match next {
                    Some(v) if v != cur => plan.set.push(((*var).to_string(), v)),
                    None => plan.remove.push((*var).to_string()),
                    _ => {}
                }
            }
        }

        for var in RUNTIME_SCOPED_PATH_VARS {
            if let Some(cur) = get_env(var) {
                let next = rewrite_colon_list(Some(&cur), Some(sp), &[], &[]);
                match next {
                    Some(v) if v != cur => plan.set.push(((*var).to_string(), v)),
                    None => plan.remove.push((*var).to_string()),
                    _ => {}
                }
            }
        }
    }

    // 2. Configure PATH / LD_LIBRARY_PATH / XDG_DATA_DIRS for target
    if let Some(tp) = target_prefix {
        let bin_dirs = collect_prefix_bin_dirs(tp, &is_dir);
        let lib_dirs = collect_prefix_lib_dirs(tp, &is_dir);
        let share_dirs: Vec<PathBuf> = ["usr/local/share", "usr/share", "share"]
            .iter()
            .map(|sub| join_posix(tp, sub))
            .filter(|d| is_dir(d))
            .collect();

        if !bin_dirs.is_empty() || strip_self.is_some() {
            let cur = get_env("PATH");
            if let Some(next) = rewrite_colon_list(
                cur.as_deref(),
                strip_self,
                &bin_dirs,
                &["/usr/local/bin", "/usr/bin", "/bin"],
            ) {
                if cur.as_deref() != Some(next.as_str()) {
                    plan.set.push(("PATH".to_string(), next));
                }
            }
        }

        if !lib_dirs.is_empty() || strip_self.is_some() {
            let cur = get_env("LD_LIBRARY_PATH");
            match rewrite_colon_list(cur.as_deref(), strip_self, &lib_dirs, &[]) {
                Some(next) if cur.as_deref() != Some(next.as_str()) => {
                    plan.set.push(("LD_LIBRARY_PATH".to_string(), next));
                }
                None if cur.is_some() => plan.remove.push("LD_LIBRARY_PATH".to_string()),
                _ => {}
            }
        }

        if !share_dirs.is_empty() || strip_self.is_some() {
            let cur = get_env("XDG_DATA_DIRS");
            if let Some(next) = rewrite_colon_list(
                cur.as_deref(),
                strip_self,
                &share_dirs,
                &["/usr/local/share", "/usr/share"],
            ) {
                if cur.as_deref() != Some(next.as_str()) {
                    plan.set.push(("XDG_DATA_DIRS".to_string(), next));
                }
            }
        }
    } else if strip_self.is_some() {
        // Launching a host command from inside a user-space runtime: strip self prefix from PATH
        // and ensure standard host bin dirs are present.
        let cur = get_env("PATH");
        if let Some(next) = rewrite_colon_list(
            cur.as_deref(),
            strip_self,
            &[],
            &["/usr/local/bin", "/usr/bin", "/bin"],
        ) {
            if cur.as_deref() != Some(next.as_str()) {
                plan.set.push(("PATH".to_string(), next));
            }
        }
    }

    plan
}

/// Patch the `Exec=` line of a generated `~/.config/autostart/xstarter.desktop` file so
/// `xstarter` can start cleanly on GUI login when installed inside a user-space runtime
/// (where `.bashrc` is typically not sourced by display managers).
pub fn patch_autostart_desktop_content(
    content: &str,
    self_prefix: &Path,
    lib_dirs: &[PathBuf],
    appimage_path: Option<&str>,
) -> Option<String> {
    let mut changed = false;
    let mut out_lines: Vec<String> = Vec::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(raw_exec) = trimmed.strip_prefix("Exec=") {
            let exec_val = raw_exec.trim();
            if exec_val.starts_with("env ") {
                out_lines.push(line.to_string());
                continue;
            }

            if let Some(appimage) = appimage_path.filter(|s| !s.trim().is_empty()) {
                let quoted = if appimage.contains(char::is_whitespace) {
                    format!("\"{}\"", appimage.replace('"', "\\\""))
                } else {
                    appimage.to_string()
                };
                out_lines.push(format!("Exec={quoted} --autostart"));
                changed = true;
                continue;
            }

            if !lib_dirs.is_empty() {
                let libs = lib_dirs
                    .iter()
                    .map(|d| normalize_posix(d))
                    .collect::<Vec<_>>()
                    .join(":");
                let root = normalize_posix(self_prefix);
                out_lines.push(format!(
                    "Exec=env XSTARTER_RUNTIME_ROOT=\"{root}\" LD_LIBRARY_PATH=\"{libs}\" {exec_val}"
                ));
                changed = true;
                continue;
            }
        }
        out_lines.push(line.to_string());
    }

    if !changed {
        return None;
    }

    let mut result = out_lines.join("\n");
    if content.ends_with('\n') {
        result.push('\n');
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn mock_env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |k: &str| map.get(k).cloned()
    }

    fn mock_set(paths: &[&str]) -> impl Fn(&Path) -> bool {
        let set: HashSet<String> = paths
            .iter()
            .map(|p| normalize_posix(Path::new(p)))
            .collect();
        move |p: &Path| set.contains(&normalize_posix(p))
    }

    #[test]
    fn infers_user_space_prefix_and_rejects_system_roots() {
        assert_eq!(
            infer_prefix_from_exe(Path::new("/home/alice/runtime/usr/bin/xstarter")),
            Some(PathBuf::from("/home/alice/runtime"))
        );
        assert_eq!(
            infer_prefix_from_exe(Path::new("/home/alice/.local/runtime/bin/xstarter")),
            Some(PathBuf::from("/home/alice/.local/runtime"))
        );
        assert_eq!(
            infer_prefix_from_dir(Path::new("/home/alice/runtime/usr/lib/x86_64-linux-gnu")),
            Some(PathBuf::from("/home/alice/runtime"))
        );
        assert_eq!(infer_prefix_from_exe(Path::new("/usr/bin/xstarter")), None);
        assert_eq!(infer_prefix_from_exe(Path::new("/usr/local/bin/xstarter")), None);
        assert_eq!(infer_prefix_from_exe(Path::new("/home/alice/repo/target/debug/xstarter")), None);
    }

    #[test]
    fn auto_detects_runtime_prefixes_and_always_keeps_host_app_dirs() {
        let env = mock_env(&[
            ("HOME", "/home/alice"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            // Runtime wrapper overrode XDG_DATA_DIRS to only point inside ~/runtime
            ("XDG_DATA_DIRS", "/home/alice/runtime/usr/share"),
            ("PATH", "/home/alice/runtime/usr/bin:/home/alice/.cargo/bin:/home/alice/custom-rt/usr/bin"),
        ]);
        let dirs = mock_set(&[
            "/home/alice/runtime",
            "/home/alice/runtime/usr/bin",
            "/home/alice/runtime/usr/share/applications",
            "/home/alice/custom-rt",
            "/home/alice/custom-rt/usr/bin",
            "/home/alice/custom-rt/usr/share/applications",
            "/home/alice/.cargo",
            "/home/alice/.cargo/bin",
            "/run/host/usr",
            "/run/host/usr/share/applications",
        ]);

        let prefixes = collect_runtime_prefixes_with(
            Some(Path::new("/home/alice/runtime/usr/bin/xstarter")),
            &env,
            &dirs,
        );
        assert_eq!(
            prefixes,
            vec![
                PathBuf::from("/home/alice/runtime"),
                PathBuf::from("/home/alice/custom-rt"),
            ]
        );

        let app_dirs = collect_application_dirs_with(&prefixes, &env, &dirs);
        // Runtime dir is tagged with RuntimePrefix so its .desktop files get remapped
        assert!(app_dirs.contains(&AppScanDir {
            dir: PathBuf::from("/home/alice/runtime/usr/share/applications"),
            origin: DesktopOrigin::RuntimePrefix(PathBuf::from("/home/alice/runtime")),
        }));
        // Host system dirs are ALWAYS scanned even when XDG_DATA_DIRS was overridden
        assert!(app_dirs.contains(&AppScanDir {
            dir: PathBuf::from("/usr/share/applications"),
            origin: DesktopOrigin::Host,
        }));
        assert!(app_dirs.contains(&AppScanDir {
            dir: PathBuf::from("/usr/local/share/applications"),
            origin: DesktopOrigin::Host,
        }));
        // Mounted host dirs are discovered in container/sandbox environments
        assert!(app_dirs.contains(&AppScanDir {
            dir: PathBuf::from("/run/host/usr/share/applications"),
            origin: DesktopOrigin::MountedHost(PathBuf::from("/run/host")),
        }));
    }

    #[test]
    fn remaps_runtime_desktop_exec_paths_and_script_args() {
        let prefix = Path::new("/home/alice/runtime");
        let files = mock_set(&[
            "/home/alice/runtime/usr/bin/gimp",
            "/home/alice/runtime/usr/bin/python3",
            "/home/alice/runtime/usr/share/mytool/main.py",
            "/usr/bin/firefox",
        ]);

        assert_eq!(
            remap_desktop_exec_for_prefix("/usr/bin/gimp --new-instance", prefix, &files),
            "/home/alice/runtime/usr/bin/gimp --new-instance"
        );
        assert_eq!(
            remap_desktop_exec_for_prefix(
                "env GTK_THEME=Adwaita python3 /usr/share/mytool/main.py --gui",
                prefix,
                &files
            ),
            "env GTK_THEME=Adwaita /home/alice/runtime/usr/bin/python3 /home/alice/runtime/usr/share/mytool/main.py --gui"
        );
        // Leaves host binary intact if not present in runtime prefix
        assert_eq!(
            remap_desktop_exec_for_prefix("/usr/bin/firefox", prefix, &files),
            "/usr/bin/firefox"
        );
    }

    #[test]
    fn sanitizes_self_runtime_env_for_host_apps_and_injects_for_runtime_apps() {
        let self_prefix = Path::new("/home/alice/runtime");
        let other_prefix = Path::new("/home/alice/opt-rt");
        let env = mock_env(&[
            (
                "LD_LIBRARY_PATH",
                "/home/alice/runtime/usr/lib/x86_64-linux-gnu:/home/alice/runtime/usr/lib",
            ),
            ("PATH", "/home/alice/runtime/usr/bin"),
            ("GIO_EXTRA_MODULES", "/home/alice/runtime/usr/lib/gio/modules"),
            ("XDG_DATA_DIRS", "/home/alice/runtime/usr/share:/usr/share"),
        ]);
        let dirs = mock_set(&[
            "/home/alice/runtime/usr/bin",
            "/home/alice/runtime/usr/lib/x86_64-linux-gnu",
            "/home/alice/runtime/usr/share",
            "/home/alice/opt-rt/usr/bin",
            "/home/alice/opt-rt/usr/lib",
            "/home/alice/opt-rt/usr/share",
        ]);

        // 1. Launching a HOST app strips self runtime LD_LIBRARY_PATH & GIO_EXTRA_MODULES and restores host PATH
        let host_plan = build_launch_env_plan(Some(self_prefix), None, &env, &dirs);
        assert!(host_plan.remove.contains(&"LD_LIBRARY_PATH".to_string()));
        assert!(host_plan.remove.contains(&"GIO_EXTRA_MODULES".to_string()));
        assert!(host_plan.set.contains(&(
            "XDG_DATA_DIRS".to_string(),
            "/usr/share".to_string()
        )));
        assert!(host_plan.set.contains(&(
            "PATH".to_string(),
            "/usr/local/bin:/usr/bin:/bin".to_string()
        )));

        // 2. Launching an app in ANOTHER runtime strips self_prefix and injects target_prefix
        let cross_plan = build_launch_env_plan(Some(self_prefix), Some(other_prefix), &env, &dirs);
        assert!(cross_plan.set.contains(&(
            "LD_LIBRARY_PATH".to_string(),
            "/home/alice/opt-rt/usr/lib".to_string()
        )));
        assert!(cross_plan.set.contains(&(
            "PATH".to_string(),
            "/home/alice/opt-rt/usr/bin:/usr/local/bin:/usr/bin:/bin".to_string()
        )));
        assert!(cross_plan.set.contains(&(
            "XDG_DATA_DIRS".to_string(),
            "/home/alice/opt-rt/usr/share:/usr/share:/usr/local/share".to_string()
        )));
    }

    #[test]
    fn patches_autostart_desktop_entry_for_runtime_prefix() {
        let original = "[Desktop Entry]\nType=Application\nName=xstarter\nExec=/home/alice/runtime/usr/bin/xstarter --autostart\n";
        let patched = patch_autostart_desktop_content(
            original,
            Path::new("/home/alice/runtime"),
            &[
                PathBuf::from("/home/alice/runtime/usr/lib/x86_64-linux-gnu"),
                PathBuf::from("/home/alice/runtime/usr/lib"),
            ],
            None,
        )
        .expect("should patch autostart Exec");

        assert!(patched.contains(
            "Exec=env XSTARTER_RUNTIME_ROOT=\"/home/alice/runtime\" LD_LIBRARY_PATH=\"/home/alice/runtime/usr/lib/x86_64-linux-gnu:/home/alice/runtime/usr/lib\" /home/alice/runtime/usr/bin/xstarter --autostart"
        ));
        // Idempotent: patching an already-patched entry is a no-op
        assert!(patch_autostart_desktop_content(
            &patched,
            Path::new("/home/alice/runtime"),
            &[PathBuf::from("/home/alice/runtime/usr/lib")],
            None,
        )
        .is_none());
    }

    #[test]
    fn collects_runtime_host_and_mounted_icon_roots_and_matches_longest_prefix() {
        let prefixes = vec![
            PathBuf::from("/home/alice/.local"),
            PathBuf::from("/home/alice/.local/runtime"),
        ];
        assert_eq!(
            find_owning_prefix(
                Path::new("/home/alice/.local/runtime/usr/bin/foo"),
                &prefixes
            ),
            Some(&PathBuf::from("/home/alice/.local/runtime"))
        );
        assert_eq!(find_owning_prefix(Path::new("/usr/bin/firefox"), &prefixes), None);

        let env = mock_env(&[("HOME", "/home/alice")]);
        let dirs = mock_set(&[
            "/home/alice/.local/runtime/usr/share/icons",
            "/home/alice/.local/runtime/usr/share/pixmaps",
            "/usr/share/icons",
            "/usr/share/pixmaps",
            "/run/host/usr",
            "/run/host/usr/share/icons",
        ]);
        let roots = collect_icon_roots_with(&prefixes, &env, &dirs);
        assert!(roots.contains(&PathBuf::from("/home/alice/.local/runtime/usr/share/icons")));
        assert!(roots.contains(&PathBuf::from("/home/alice/.local/runtime/usr/share/pixmaps")));
        assert!(roots.contains(&PathBuf::from("/usr/share/icons")));
        assert!(roots.contains(&PathBuf::from("/run/host/usr/share/icons")));
    }
}
