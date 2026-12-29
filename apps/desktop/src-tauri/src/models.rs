use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub hotkey: String,
    pub autostart: bool,
    pub hide_on_blur: bool,
    pub theme: String,        // "system" | "light" | "dark"
    pub theme_preset: String, // "indigo" | "ocean" | "emerald" | "amber" | "rose" | "graphite"
    pub language: String,     // "zh-CN" | "en-US"
    pub registry_urls: Vec<String>,
    pub developer_mode: bool,
    pub download_mirror_prefix: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            hotkey: "Alt+Space".to_string(),
            autostart: false,
            hide_on_blur: true,
            theme: "system".to_string(),
            theme_preset: "indigo".to_string(),
            language: "zh-CN".to_string(),
            registry_urls: vec![],
            developer_mode: false,
            download_mirror_prefix: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub tauri_version: String,
    pub data_dir: String,
    pub plugins_dir: String,
    /// On Linux: "wayland" or "x11" (if detected); None on Windows/macOS
    pub session_type: Option<String>,
    /// False on pure Linux Wayland sessions where global shortcuts require compositor binding
    pub global_shortcuts_supported: bool,
    /// On Linux: detected user-space runtime prefix (e.g. ~/runtime via apt-local), if any
    pub runtime_prefix: Option<String>,
    /// Optional initial view requested via CLI on cold start ("clipboard" | "settings")
    pub initial_view: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginEntry {
    pub view: Option<String>,
    pub worker: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginTrigger {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    pub regex: Option<String>,
    pub mode: String, // "inline" | "view"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSettingSchema {
    pub key: String,
    #[serde(rename = "type")]
    pub field_type: String,
    pub label: String,
    pub description: Option<String>,
    pub default: Option<Value>,
    pub options: Option<Vec<Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default = "default_api_version")]
    pub api_version: String,
    #[serde(default)]
    pub min_host_version: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    pub icon: Option<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub homepage: Option<String>,
    /// Supported host platforms ("windows", "macos", "linux"). Empty means all platforms.
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default)]
    pub modes: Vec<String>, // ["inline", "view"]
    pub entry: Option<PluginEntry>,
    #[serde(default)]
    pub triggers: Vec<PluginTrigger>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub settings_schema: Vec<PluginSettingSchema>,
}

fn default_api_version() -> String {
    "1".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledExternalPlugin {
    pub manifest: PluginManifest,
    pub install_dir: String,
    pub icon_url: Option<String>,
    pub supported_on_current_platform: bool,
    #[serde(default = "default_true")]
    pub host_version_compatible: bool,
    #[serde(default)]
    pub is_dev: bool,
    #[serde(default)]
    pub dev_url: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginStateRecord {
    pub plugin_id: String,
    pub enabled: bool,
    pub custom_keywords: Vec<String>,
    pub config: Value,
    pub source_type: String, // "builtin" | "external"
    pub installed_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardItem {
    pub id: String,
    pub content_type: String, // "text" | "image"
    pub text_content: Option<String>,
    pub image_path: Option<String>,
    pub content_hash: String,
    pub preview: String,
    pub byte_size: i64,
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub keywords: String,
    pub exec_path: String,
    #[serde(default)]
    pub target_path: Option<String>,
    pub args: Option<String>,
    pub working_dir: Option<String>,
    pub icon_path: Option<String>,
    pub source: String, // "start_menu" | "desktop" | "registry" | "uwp" | "custom_dir" | "manual"
    #[serde(default)]
    pub root_dir: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub customized: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualAppInput {
    pub name: String,
    pub keywords: Option<String>,
    pub exec_path: String,
    pub args: Option<String>,
    pub working_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAppEntryInput {
    pub id: String,
    pub name: String,
    pub keywords: Option<String>,
    pub exec_path: String,
    pub args: Option<String>,
    pub working_dir: Option<String>,
    #[serde(default)]
    pub hidden: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageStat {
    pub item_key: String,
    pub plugin_id: String,
    pub launch_count: i64,
    pub last_used_at: i64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemCommandKind {
    Lock,
    Sleep,
    Restart,
    Shutdown,
    EmptyTrash,
}
