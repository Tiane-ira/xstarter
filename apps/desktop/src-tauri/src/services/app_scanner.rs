use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use uuid::Uuid;

use crate::db::Database;
use crate::error::AppError;
use crate::models::{AppEntry, ManualAppInput};
use crate::platform::PlatformAdapter;

pub struct AppScannerService {
    db: Arc<Database>,
    platform: Arc<Box<dyn PlatformAdapter>>,
    icon_cache_dir: PathBuf,
}

impl AppScannerService {
    pub fn new(
        db: Arc<Database>,
        platform: Arc<Box<dyn PlatformAdapter>>,
        icon_cache_dir: PathBuf,
    ) -> Self {
        let _ = std::fs::create_dir_all(&icon_cache_dir);
        Self {
            db,
            platform,
            icon_cache_dir,
        }
    }

    pub fn list_cached(&self) -> Result<Vec<AppEntry>, AppError> {
        self.db.list_apps()
    }

    pub fn refresh_index(&self) -> Result<Vec<AppEntry>, AppError> {
        let mut scanned = self.platform.scan_system_apps(&self.icon_cache_dir)?;

        // Read customDirs from builtin.application plugin config
        let custom_dirs = self.get_custom_scan_dirs();
        for dir in custom_dirs {
            let p = Path::new(&dir);
            if let Ok(extra) = self.platform.scan_custom_directory(p, &self.icon_cache_dir) {
                scanned.extend(extra);
            }
        }

        self.db.replace_scanned_apps(&scanned)?;
        self.db.list_apps()
    }

    pub fn add_manual_app(&self, input: ManualAppInput) -> Result<AppEntry, AppError> {
        let name = input.name.trim().to_string();
        let exec_path = input.exec_path.trim().to_string();
        if name.is_empty() || exec_path.is_empty() {
            return Err(AppError::Platform("Name and executable path are required".to_string()));
        }

        let icon_path = self
            .platform
            .extract_icon_to_png(Path::new(&exec_path), &self.icon_cache_dir);

        let entry = AppEntry {
            id: format!("manual_{}", Uuid::new_v4().simple()),
            name,
            keywords: input.keywords.unwrap_or_default().trim().to_string(),
            exec_path,
            target_path: None,
            args: input.args.filter(|s| !s.trim().is_empty()),
            working_dir: input.working_dir.filter(|s| !s.trim().is_empty()),
            icon_path,
            source: "manual".to_string(),
            updated_at: Utc::now().timestamp_millis(),
        };
        self.db.upsert_manual_app(&entry)?;
        Ok(entry)
    }

    pub fn delete_manual_app(&self, id: &str) -> Result<(), AppError> {
        self.db.delete_manual_app(id)
    }

    pub fn launch(&self, exec_path: &str, args: Option<&str>, working_dir: Option<&str>) -> Result<(), AppError> {
        self.platform.launch_app(exec_path, args, working_dir)
    }

    fn get_custom_scan_dirs(&self) -> Vec<String> {
        let Ok(cfg) = self.db.get_plugin_config("builtin.application") else {
            return Vec::new();
        };
        cfg.get("customDirs")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }
}
