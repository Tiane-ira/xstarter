use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;
use zip::ZipArchive;

use crate::error::AppError;
use crate::models::{InstalledExternalPlugin, PluginManifest};

pub const VALID_PLATFORMS: &[&str] = &["windows", "macos", "linux"];
const DEV_MOUNTS_FILE: &str = ".dev-mounts.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevPluginMount {
    pub plugin_id: String,
    pub dir_path: String,
    #[serde(default)]
    pub dev_url: Option<String>,
}

pub fn current_platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "windows",
        "macos" => "macos",
        "linux" => "linux",
        other => other,
    }
}

pub fn current_host_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn normalize_platform(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "windows" | "win32" => Some("windows"),
        "macos" | "darwin" => Some("macos"),
        "linux" => Some("linux"),
        _ => None,
    }
}

pub fn is_manifest_supported_on(platforms: &[String], target_os: &str) -> bool {
    if platforms.is_empty() {
        return true;
    }
    let Some(target) = normalize_platform(target_os) else {
        return true;
    };
    platforms
        .iter()
        .filter_map(|p| normalize_platform(p))
        .any(|p| p == target)
}

/// Compares two SemVer strings (strips optional leading 'v' and build metadata).
pub fn compare_semver(a: &str, b: &str) -> std::cmp::Ordering {
    fn parse(v: &str) -> ([u64; 3], String) {
        let clean = v
            .trim()
            .trim_start_matches(['v', 'V'])
            .split('+')
            .next()
            .unwrap_or("");
        let (core, pre) = match clean.split_once('-') {
            Some((c, p)) => (c, p.to_string()),
            None => (clean, String::new()),
        };
        let mut nums = [0u64; 3];
        for (idx, part) in core.split('.').take(3).enumerate() {
            nums[idx] = part.parse::<u64>().unwrap_or(0);
        }
        (nums, pre)
    }

    let (a_nums, a_pre) = parse(a);
    let (b_nums, b_pre) = parse(b);
    let core_cmp = a_nums.cmp(&b_nums);
    if core_cmp != std::cmp::Ordering::Equal {
        return core_cmp;
    }
    match (a_pre.is_empty(), b_pre.is_empty()) {
        (true, true) => std::cmp::Ordering::Equal,
        (true, false) => std::cmp::Ordering::Greater,
        (false, true) => std::cmp::Ordering::Less,
        (false, false) => a_pre.cmp(&b_pre),
    }
}

pub fn is_host_version_compatible(min_host_version: Option<&str>, current_version: &str) -> bool {
    let Some(min_raw) = min_host_version else {
        return true;
    };
    let min = min_raw.trim();
    if min.is_empty() {
        return true;
    }
    compare_semver(current_version, min) != std::cmp::Ordering::Less
}

pub fn validate_dev_url(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(AppError::InvalidManifest("Dev URL cannot be empty".to_string()));
    }
    let rest = trimmed
        .strip_prefix("http://")
        .ok_or_else(|| AppError::InvalidManifest("Dev URL must start with http://localhost or http://127.0.0.1".to_string()))?;
    let host_port = rest.split('/').next().unwrap_or("");
    let host = host_port.split(':').next().unwrap_or("");
    if host != "localhost" && host != "127.0.0.1" {
        return Err(AppError::InvalidManifest(
            "Dev URL is restricted to localhost or 127.0.0.1 for security".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

pub struct PluginManager {
    plugins_dir: PathBuf,
    cache: RwLock<HashMap<String, InstalledExternalPlugin>>,
}

impl PluginManager {
    pub fn new(plugins_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&plugins_dir);
        let mgr = Self {
            plugins_dir,
            cache: RwLock::new(HashMap::new()),
        };
        let _ = mgr.reload();
        mgr
    }

    fn dev_mounts_path(&self) -> PathBuf {
        self.plugins_dir.join(DEV_MOUNTS_FILE)
    }

    fn read_dev_mounts(&self) -> Vec<DevPluginMount> {
        let path = self.dev_mounts_path();
        if !path.is_file() {
            return vec![];
        }
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<DevPluginMount>>(&raw).ok())
            .unwrap_or_default()
    }

    fn write_dev_mounts(&self, mounts: &[DevPluginMount]) -> Result<(), AppError> {
        std::fs::create_dir_all(&self.plugins_dir)?;
        let raw = serde_json::to_string_pretty(mounts)?;
        std::fs::write(self.dev_mounts_path(), raw)?;
        Ok(())
    }

    fn build_installed_record(
        manifest: PluginManifest,
        install_dir: &Path,
        is_dev: bool,
        dev_url: Option<String>,
    ) -> InstalledExternalPlugin {
        let icon_url = manifest
            .icon
            .as_ref()
            .map(|ic| format!("xplugin://{}/{}", manifest.id, ic.trim_start_matches('/')));
        let supported_on_current_platform =
            is_manifest_supported_on(&manifest.platforms, current_platform());
        let host_version_compatible =
            is_host_version_compatible(manifest.min_host_version.as_deref(), current_host_version());
        InstalledExternalPlugin {
            install_dir: install_dir.to_string_lossy().to_string(),
            icon_url,
            supported_on_current_platform,
            host_version_compatible,
            is_dev,
            dev_url,
            manifest,
        }
    }

    pub fn reload(&self) -> Result<Vec<InstalledExternalPlugin>, AppError> {
        std::fs::create_dir_all(&self.plugins_dir)?;
        let mut map = HashMap::new();

        for entry in std::fs::read_dir(&self.plugins_dir)? {
            let entry = match entry {
                Ok(e) => e,
                Err(_) => continue,
            };
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let manifest_path = path.join("manifest.json");
            if !manifest_path.is_file() {
                continue;
            }
            if let Ok(manifest) = load_and_validate_manifest(&manifest_path) {
                let id = manifest.id.clone();
                map.insert(id, Self::build_installed_record(manifest, &path, false, None));
            }
        }

        // Overlay developer-mounted plugin directories (take precedence over installed copy)
        for mount in self.read_dev_mounts() {
            let dir = PathBuf::from(&mount.dir_path);
            let manifest_path = dir.join("manifest.json");
            if !dir.is_dir() || !manifest_path.is_file() {
                continue;
            }
            if let Ok(manifest) = load_and_validate_manifest(&manifest_path) {
                let id = manifest.id.clone();
                map.insert(
                    id,
                    Self::build_installed_record(manifest, &dir, true, mount.dev_url.clone()),
                );
            }
        }

        let mut list: Vec<InstalledExternalPlugin> = map.values().cloned().collect();
        list.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));

        if let Ok(mut guard) = self.cache.write() {
            *guard = map;
        }
        Ok(list)
    }

    pub fn list(&self) -> Vec<InstalledExternalPlugin> {
        let mut list: Vec<InstalledExternalPlugin> = self
            .cache
            .read()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default();
        list.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
        list
    }

    pub fn has_permission(&self, plugin_id: &str, permission: &str) -> bool {
        if plugin_id.starts_with("builtin.") {
            return true;
        }
        self.cache
            .read()
            .ok()
            .and_then(|g| {
                g.get(plugin_id).map(|p| {
                    p.supported_on_current_platform
                        && p.host_version_compatible
                        && p.manifest.permissions.iter().any(|perm| perm == permission)
                })
            })
            .unwrap_or(false)
    }

    pub fn ensure_supported(&self, plugin_id: &str) -> Result<(), AppError> {
        if plugin_id.starts_with("builtin.") {
            return Ok(());
        }
        let guard = self
            .cache
            .read()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        if let Some(plugin) = guard.get(plugin_id) {
            if !plugin.supported_on_current_platform {
                return Err(AppError::UnsupportedPlatform {
                    plugin_id: plugin_id.to_string(),
                    current: current_platform().to_string(),
                    supported: plugin.manifest.platforms.join(", "),
                });
            }
            if !plugin.host_version_compatible {
                return Err(AppError::HostVersionTooOld {
                    plugin_id: plugin_id.to_string(),
                    required: plugin
                        .manifest
                        .min_host_version
                        .clone()
                        .unwrap_or_default(),
                    current: current_host_version().to_string(),
                });
            }
        }
        Ok(())
    }

    pub fn read_worker_script(&self, plugin_id: &str) -> Result<String, AppError> {
        self.ensure_supported(plugin_id)?;
        let worker_rel = {
            let guard = self
                .cache
                .read()
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let plugin = guard
                .get(plugin_id)
                .ok_or_else(|| AppError::NotFound(format!("Plugin {plugin_id} not found")))?;
            plugin
                .manifest
                .entry
                .as_ref()
                .and_then(|e| e.worker.clone())
                .filter(|w| !w.trim().is_empty())
                .ok_or_else(|| AppError::NotFound(format!("Plugin {plugin_id} has no worker entry")))?
        };
        let (bytes, _) = self.resolve_asset(plugin_id, &worker_rel)?;
        String::from_utf8(bytes)
            .map_err(|e| AppError::InvalidManifest(format!("Worker script is not valid UTF-8: {e}")))
    }

    fn check_manifest_compatibility(manifest: &PluginManifest) -> Result<(), AppError> {
        if !is_manifest_supported_on(&manifest.platforms, current_platform()) {
            return Err(AppError::UnsupportedPlatform {
                plugin_id: manifest.id.clone(),
                current: current_platform().to_string(),
                supported: manifest.platforms.join(", "),
            });
        }
        if !is_host_version_compatible(manifest.min_host_version.as_deref(), current_host_version()) {
            return Err(AppError::HostVersionTooOld {
                plugin_id: manifest.id.clone(),
                required: manifest.min_host_version.clone().unwrap_or_default(),
                current: current_host_version().to_string(),
            });
        }
        Ok(())
    }

    pub fn import_from_dir(&self, source_dir: &Path) -> Result<InstalledExternalPlugin, AppError> {
        if !source_dir.is_dir() {
            return Err(AppError::InvalidManifest("Selected path is not a directory".to_string()));
        }
        let manifest_path = source_dir.join("manifest.json");
        let manifest = load_and_validate_manifest(&manifest_path)?;
        Self::check_manifest_compatibility(&manifest)?;

        let dest_dir = self.plugins_dir.join(&manifest.id);
        if dest_dir.exists() {
            std::fs::remove_dir_all(&dest_dir)?;
        }
        copy_dir_recursive(source_dir, &dest_dir)?;

        self.reload()?;
        self.cache
            .read()
            .ok()
            .and_then(|g| g.get(&manifest.id).cloned())
            .ok_or_else(|| AppError::Internal("Failed to load installed plugin".to_string()))
    }

    pub fn mount_dev_dir(
        &self,
        source_dir: &Path,
        dev_url: Option<String>,
    ) -> Result<InstalledExternalPlugin, AppError> {
        if !source_dir.is_dir() {
            return Err(AppError::InvalidManifest("Selected path is not a directory".to_string()));
        }
        let validated_url = match dev_url {
            Some(ref u) if !u.trim().is_empty() => Some(validate_dev_url(u)?),
            _ => None,
        };

        let mut canonical = source_dir.canonicalize()?;
        // If mounting a Vite/TS source folder without a devUrl, automatically prefer its built `dist/` folder
        // when `dist/manifest.json` exists, avoiding a blank view from uncompiled `/src/main.tsx`.
        if validated_url.is_none()
            && canonical.join("package.json").is_file()
            && canonical.join("dist").join("manifest.json").is_file()
        {
            canonical = canonical.join("dist").canonicalize()?;
        }

        let manifest_path = canonical.join("manifest.json");
        let manifest = load_and_validate_manifest(&manifest_path)?;
        Self::check_manifest_compatibility(&manifest)?;

        let mut mounts = self.read_dev_mounts();
        mounts.retain(|m| m.plugin_id != manifest.id);
        mounts.push(DevPluginMount {
            plugin_id: manifest.id.clone(),
            dir_path: canonical.to_string_lossy().to_string(),
            dev_url: validated_url,
        });
        self.write_dev_mounts(&mounts)?;
        self.reload()?;

        self.cache
            .read()
            .ok()
            .and_then(|g| g.get(&manifest.id).cloned())
            .ok_or_else(|| AppError::Internal("Failed to load mounted dev plugin".to_string()))
    }

    pub fn unmount_dev_plugin(&self, plugin_id: &str) -> Result<(), AppError> {
        validate_plugin_id(plugin_id)?;
        let mut mounts = self.read_dev_mounts();
        mounts.retain(|m| m.plugin_id != plugin_id);
        self.write_dev_mounts(&mounts)?;
        self.reload()?;
        Ok(())
    }

    pub fn install_from_archive_bytes(
        &self,
        bytes: &[u8],
        expected_sha256: Option<&str>,
    ) -> Result<InstalledExternalPlugin, AppError> {
        if let Some(expected_raw) = expected_sha256 {
            let expected = expected_raw.trim().to_ascii_lowercase();
            if !expected.is_empty() {
                let mut hasher = Sha256::new();
                hasher.update(bytes);
                let actual = hex::encode(hasher.finalize());
                if actual != expected {
                    return Err(AppError::ChecksumMismatch { expected, actual });
                }
            }
        }

        std::fs::create_dir_all(&self.plugins_dir)?;
        let temp_archive = self
            .plugins_dir
            .join(format!(".download-{}.xplugin", uuid::Uuid::new_v4()));
        std::fs::write(&temp_archive, bytes)?;
        let result = self.import_from_archive(&temp_archive);
        let _ = std::fs::remove_file(&temp_archive);
        result
    }

    pub fn import_from_archive(&self, archive_path: &Path) -> Result<InstalledExternalPlugin, AppError> {
        let file = File::open(archive_path)?;
        let mut archive = ZipArchive::new(file)?;

        // Extract to a staging directory inside plugins_dir
        let staging_dir = self
            .plugins_dir
            .join(format!(".staging-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&staging_dir)?;

        let extract_result = (|| -> Result<PathBuf, AppError> {
            for i in 0..archive.len() {
                let mut entry = archive.by_index(i)?;
                let Some(enclosed) = entry.enclosed_name() else {
                    return Err(AppError::InvalidManifest("Archive contains unsafe path".to_string()));
                };
                let out_path = staging_dir.join(enclosed);
                if entry.is_dir() {
                    std::fs::create_dir_all(&out_path)?;
                } else {
                    if let Some(parent) = out_path.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    let mut out_file = File::create(&out_path)?;
                    std::io::copy(&mut entry, &mut out_file)?;
                }
            }

            // Support manifest.json at archive root or one nested folder deep
            if staging_dir.join("manifest.json").is_file() {
                return Ok(staging_dir.clone());
            }
            for item in std::fs::read_dir(&staging_dir)? {
                let item = item?;
                let p = item.path();
                if p.is_dir() && p.join("manifest.json").is_file() {
                    return Ok(p);
                }
            }
            Err(AppError::InvalidManifest(
                "Archive does not contain manifest.json at root or top-level folder".to_string(),
            ))
        })();

        let installed = match extract_result {
            Ok(plugin_root) => {
                let res = self.import_from_dir(&plugin_root);
                let _ = std::fs::remove_dir_all(&staging_dir);
                res
            }
            Err(err) => {
                let _ = std::fs::remove_dir_all(&staging_dir);
                Err(err)
            }
        }?;

        Ok(installed)
    }

    pub fn uninstall(&self, plugin_id: &str) -> Result<(), AppError> {
        validate_plugin_id(plugin_id)?;

        // If mounted in dev mode, unmount only (never delete developer's source directory)
        let mut mounts = self.read_dev_mounts();
        let was_dev = mounts.iter().any(|m| m.plugin_id == plugin_id);
        if was_dev {
            mounts.retain(|m| m.plugin_id != plugin_id);
            self.write_dev_mounts(&mounts)?;
        }

        let dest_dir = self.plugins_dir.join(plugin_id);
        if dest_dir.exists() {
            std::fs::remove_dir_all(&dest_dir)?;
        }
        self.reload()?;
        Ok(())
    }

    /// Safely resolve an asset inside a plugin directory for `xplugin://<plugin_id>/<rel_path>`
    pub fn resolve_asset(&self, plugin_id: &str, rel_path: &str) -> Result<(Vec<u8>, String), AppError> {
        validate_plugin_id(plugin_id)?;
        let plugin_root = self
            .cache
            .read()
            .ok()
            .and_then(|g| g.get(plugin_id).map(|p| PathBuf::from(&p.install_dir)))
            .unwrap_or_else(|| self.plugins_dir.join(plugin_id));
        let canonical_root = plugin_root
            .canonicalize()
            .map_err(|_| AppError::NotFound(format!("Plugin {plugin_id} not found")))?;

        let clean_rel = rel_path.trim_start_matches('/').replace('\\', "/");
        if clean_rel.is_empty() || clean_rel.contains("..") {
            return Err(AppError::NotFound("Invalid asset path".to_string()));
        }

        let target = canonical_root.join(&clean_rel);
        let canonical_target = target
            .canonicalize()
            .map_err(|_| AppError::NotFound(format!("Asset {clean_rel} not found")))?;

        if !canonical_target.starts_with(&canonical_root) || !canonical_target.is_file() {
            return Err(AppError::NotFound("Asset access denied".to_string()));
        }

        let mut bytes = Vec::new();
        File::open(&canonical_target)?.read_to_end(&mut bytes)?;
        let mime = mime_guess::from_path(&canonical_target)
            .first_or_octet_stream()
            .essence_str()
            .to_string();
        Ok((bytes, mime))
    }
}

pub fn validate_plugin_id(id: &str) -> Result<(), AppError> {
    if id.is_empty() || id.len() > 80 {
        return Err(AppError::InvalidManifest("Plugin id must be 1..80 chars".to_string()));
    }
    if id.starts_with("builtin.") {
        return Err(AppError::InvalidManifest("Plugin id cannot start with 'builtin.'".to_string()));
    }
    let ok = id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-' || c == '_');
    if !ok || id.contains("..") {
        return Err(AppError::InvalidManifest(
            "Plugin id may only contain lowercase ASCII letters, digits, '.', '-', '_'".to_string(),
        ));
    }
    Ok(())
}

pub fn load_and_validate_manifest(path: &Path) -> Result<PluginManifest, AppError> {
    if !path.is_file() {
        return Err(AppError::InvalidManifest("manifest.json not found".to_string()));
    }
    let raw = std::fs::read_to_string(path)?;
    let mut manifest: PluginManifest = serde_json::from_str(&raw)
        .map_err(|e| AppError::InvalidManifest(format!("JSON parse error: {e}")))?;

    validate_plugin_id(&manifest.id)?;
    if manifest.name.trim().is_empty() {
        return Err(AppError::InvalidManifest("Plugin name is required".to_string()));
    }
    if manifest.version.trim().is_empty() {
        return Err(AppError::InvalidManifest("Plugin version is required".to_string()));
    }
    if manifest.modes.is_empty() {
        return Err(AppError::InvalidManifest("Plugin must declare at least one mode ('inline' or 'view')".to_string()));
    }
    if !manifest.platforms.is_empty() {
        let mut normalized = Vec::with_capacity(manifest.platforms.len());
        for raw_plat in &manifest.platforms {
            let Some(p) = normalize_platform(raw_plat) else {
                return Err(AppError::InvalidManifest(format!(
                    "Unsupported platform identifier '{raw_plat}' (expected one of: {})",
                    VALID_PLATFORMS.join(", ")
                )));
            };
            if !normalized.iter().any(|existing: &String| existing == p) {
                normalized.push(p.to_string());
            }
        }
        manifest.platforms = normalized;
    }
    Ok(manifest)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), AppError> {
    let canonical_src = src.canonicalize()?;
    std::fs::create_dir_all(dst)?;
    for entry in WalkDir::new(&canonical_src).into_iter().filter_map(|e| e.ok()) {
        let path = entry.path();
        let rel = path
            .strip_prefix(&canonical_src)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        // Skip node_modules or dotfiles like .git
        if rel
            .components()
            .any(|c| c.as_os_str() == "node_modules" || c.as_os_str() == ".git")
        {
            continue;
        }
        let target = dst.join(rel);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&target)?;
        } else if entry.file_type().is_file() {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(path, &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn validates_plugin_id_rules() {
        assert!(validate_plugin_id("com.xstarter.json-formatter").is_ok());
        assert!(validate_plugin_id("builtin.evil").is_err());
        assert!(validate_plugin_id("../escape").is_err());
        assert!(validate_plugin_id("UpperCase").is_err());
    }

    #[test]
    fn enforces_semver_and_min_host_version() {
        assert!(is_host_version_compatible(None, "0.0.1"));
        assert!(is_host_version_compatible(Some("0.0.1"), "0.0.1"));
        assert!(is_host_version_compatible(Some("0.1.0"), "0.2.0"));
        assert!(!is_host_version_compatible(Some("99.0.0"), "0.0.1"));

        let tmp = std::env::temp_dir().join(format!("xstarter_ver_test_{}", uuid::Uuid::new_v4()));
        let src = tmp.join("future_plugin");
        let store = tmp.join("plugins");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(
            src.join("manifest.json"),
            r#"{
              "id": "com.test.future",
              "name": "Future",
              "version": "1.0.0",
              "minHostVersion": "99.0.0",
              "modes": ["view"],
              "entry": { "view": "index.html" },
              "permissions": ["storage"]
            }"#,
        )
        .unwrap();
        std::fs::write(src.join("index.html"), "<p>future</p>").unwrap();

        let mgr = PluginManager::new(store);
        assert!(matches!(
            mgr.import_from_dir(&src),
            Err(AppError::HostVersionTooOld { .. })
        ));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn imports_dir_checks_permissions_and_blocks_path_traversal() {
        let tmp = std::env::temp_dir().join(format!("xstarter_test_{}", uuid::Uuid::new_v4()));
        let src = tmp.join("src_plugin");
        let store = tmp.join("plugins");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(
            src.join("manifest.json"),
            r#"{
              "id": "com.test.sample",
              "name": "Sample",
              "version": "1.0.0",
              "modes": ["view"],
              "entry": { "view": "index.html" },
              "permissions": ["storage"]
            }"#,
        )
        .unwrap();
        std::fs::write(src.join("index.html"), "<h1>hello</h1>").unwrap();

        let mgr = PluginManager::new(store);
        let installed = mgr.import_from_dir(&src).unwrap();
        assert_eq!(installed.manifest.id, "com.test.sample");
        assert!(mgr.has_permission("com.test.sample", "storage"));
        assert!(!mgr.has_permission("com.test.sample", "clipboard.read"));

        let (bytes, mime) = mgr.resolve_asset("com.test.sample", "index.html").unwrap();
        assert_eq!(String::from_utf8_lossy(&bytes), "<h1>hello</h1>");
        assert!(mime.contains("text/html"));
        assert!(mgr.resolve_asset("com.test.sample", "../manifest.json").is_err());

        mgr.uninstall("com.test.sample").unwrap();
        assert!(mgr.list().is_empty());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mounts_dev_directory_live_without_deleting_source_on_unmount() {
        let tmp = std::env::temp_dir().join(format!("xstarter_dev_test_{}", uuid::Uuid::new_v4()));
        let dev_src = tmp.join("my_dev_plugin");
        let store = tmp.join("plugins");
        std::fs::create_dir_all(&dev_src).unwrap();
        std::fs::write(
            dev_src.join("manifest.json"),
            r#"{
              "id": "com.test.devlive",
              "name": "Dev Live",
              "version": "0.1.0",
              "modes": ["view"],
              "entry": { "view": "index.html" },
              "permissions": ["storage"]
            }"#,
        )
        .unwrap();
        std::fs::write(dev_src.join("index.html"), "<h1>v1</h1>").unwrap();

        let mgr = PluginManager::new(store);
        let mounted = mgr
            .mount_dev_dir(&dev_src, Some("http://localhost:5175".to_string()))
            .unwrap();
        assert!(mounted.is_dev);
        assert_eq!(mounted.dev_url.as_deref(), Some("http://localhost:5175"));

        // Live edit in source dir is reflected immediately without re-importing
        std::fs::write(dev_src.join("index.html"), "<h1>v2</h1>").unwrap();
        let (bytes, _) = mgr.resolve_asset("com.test.devlive", "index.html").unwrap();
        assert_eq!(String::from_utf8_lossy(&bytes), "<h1>v2</h1>");

        // Unmounting must NOT delete developer's source directory
        mgr.unmount_dev_plugin("com.test.devlive").unwrap();
        assert!(mgr.list().is_empty());
        assert!(dev_src.join("index.html").is_file());

        // Non-localhost dev URL must be rejected
        assert!(validate_dev_url("https://evil.example.com").is_err());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mount_dev_dir_prefers_built_dist_when_no_dev_url() {
        let tmp = std::env::temp_dir().join(format!("xstarter_dist_dev_{}", uuid::Uuid::new_v4()));
        let store = tmp.join("plugins");
        let dev_src = tmp.join("my-plugin");
        let dev_dist = dev_src.join("dist");
        std::fs::create_dir_all(&dev_dist).unwrap();

        let manifest_json = r#"{
          "id": "com.test.autodist",
          "name": "Auto Dist",
          "version": "0.1.0",
          "modes": ["view"],
          "entry": { "view": "index.html" },
          "permissions": []
        }"#;
        std::fs::write(dev_src.join("package.json"), "{}").unwrap();
        std::fs::write(dev_src.join("manifest.json"), manifest_json).unwrap();
        std::fs::write(dev_src.join("index.html"), "<script src='/src/main.tsx'></script>").unwrap();
        std::fs::write(dev_dist.join("manifest.json"), manifest_json).unwrap();
        std::fs::write(dev_dist.join("index.html"), "<h1>built</h1>").unwrap();

        let mgr = PluginManager::new(store);
        let mounted = mgr.mount_dev_dir(&dev_src, None).unwrap();
        assert!(mounted.install_dir.ends_with("dist"));
        let (bytes, _) = mgr.resolve_asset("com.test.autodist", "index.html").unwrap();
        assert_eq!(String::from_utf8_lossy(&bytes), "<h1>built</h1>");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn verifies_sha256_before_installing_archive_bytes() {
        let tmp = std::env::temp_dir().join(format!("xstarter_sha_test_{}", uuid::Uuid::new_v4()));
        let store = tmp.join("plugins");
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("manifest.json", opts).unwrap();
            zip.write_all(
                br#"{
                  "id": "com.test.remote",
                  "name": "Remote",
                  "version": "1.0.0",
                  "modes": ["view"],
                  "entry": { "view": "index.html" },
                  "permissions": []
                }"#,
            )
            .unwrap();
            zip.start_file("index.html", opts).unwrap();
            zip.write_all(b"<p>remote</p>").unwrap();
            zip.finish().unwrap();
        }
        let archive_bytes = cursor.into_inner();
        let mut hasher = Sha256::new();
        hasher.update(&archive_bytes);
        let expected_sha = hex::encode(hasher.finalize());

        let mgr = PluginManager::new(store);
        assert!(matches!(
            mgr.install_from_archive_bytes(&archive_bytes, Some("0000deadbeef")),
            Err(AppError::ChecksumMismatch { .. })
        ));

        let installed = mgr
            .install_from_archive_bytes(&archive_bytes, Some(&expected_sha))
            .unwrap();
        assert_eq!(installed.manifest.id, "com.test.remote");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    #[ignore = "live network smoke test against GitHub Releases"]
    fn downloads_and_installs_official_json_formatter_via_reqwest() {
        let url = "https://github.com/Tiane-ira/xstarter-plugin/releases/download/json-formatter@1.1.0/json-formatter-1.1.0.xplugin";
        let expected_sha = "8bf43ff39cb0b3bc8e11a4db9893e7ededcb0aceb7c40f3eb6bc13c27db51c55";

        let bytes = tauri::async_runtime::block_on(async {
            let client = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(60))
                .user_agent("xstarter-test/0.0.1")
                .build()
                .expect("build reqwest client");
            let resp = client.get(url).send().await.expect("GET json-formatter");
            assert!(resp.status().is_success(), "HTTP {}", resp.status());
            resp.bytes().await.expect("read body").to_vec()
        });

        let tmp = std::env::temp_dir().join(format!("xstarter_live_test_{}", uuid::Uuid::new_v4()));
        let mgr = PluginManager::new(tmp.join("plugins"));
        let installed = mgr
            .install_from_archive_bytes(&bytes, Some(expected_sha))
            .expect("install official json-formatter");
        assert_eq!(installed.manifest.id, "com.xstarter.json-formatter");
        assert_eq!(installed.manifest.version, "1.1.0");
        let (html, mime) = mgr.resolve_asset("com.xstarter.json-formatter", "index.html").unwrap();
        assert!(!html.is_empty());
        assert!(mime.contains("text/html"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn enforces_manifest_platform_compatibility() {
        assert!(is_manifest_supported_on(&[], "linux"));
        assert!(is_manifest_supported_on(&["macos".into(), "linux".into()], "macos"));
        assert!(!is_manifest_supported_on(&["macos".into(), "linux".into()], "windows"));

        let other_platform = match current_platform() {
            "windows" => "macos",
            "macos" => "linux",
            _ => "windows",
        };

        let tmp = std::env::temp_dir().join(format!("xstarter_plat_test_{}", uuid::Uuid::new_v4()));
        let src = tmp.join("src_other");
        let store = tmp.join("plugins");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(
            src.join("manifest.json"),
            format!(
                r#"{{
                  "id": "com.test.other-os",
                  "name": "Other OS Only",
                  "version": "1.0.0",
                  "platforms": ["{other_platform}"],
                  "modes": ["view"],
                  "entry": {{ "view": "index.html" }},
                  "permissions": ["storage"]
                }}"#
            ),
        )
        .unwrap();
        std::fs::write(src.join("index.html"), "<p>hi</p>").unwrap();

        let mgr = PluginManager::new(store.clone());
        assert!(matches!(
            mgr.import_from_dir(&src),
            Err(AppError::UnsupportedPlatform { .. })
        ));

        let preinstalled = store.join("com.test.other-os");
        std::fs::create_dir_all(&preinstalled).unwrap();
        std::fs::copy(src.join("manifest.json"), preinstalled.join("manifest.json")).unwrap();
        std::fs::copy(src.join("index.html"), preinstalled.join("index.html")).unwrap();

        let list = mgr.reload().unwrap();
        assert_eq!(list.len(), 1);
        assert!(!list[0].supported_on_current_platform);
        assert!(!mgr.has_permission("com.test.other-os", "storage"));
        assert!(matches!(
            mgr.ensure_supported("com.test.other-os"),
            Err(AppError::UnsupportedPlatform { .. })
        ));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
