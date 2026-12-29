use std::path::Path;
use std::sync::Mutex;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::error::AppError;
use crate::models::{AppEntry, AppSettings, ClipboardItem, PluginStateRecord, UsageStat};

pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    pub fn open(db_path: &Path) -> Result<Self, AppError> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> Result<(), AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS plugin_states (
                plugin_id TEXT PRIMARY KEY,
                enabled INTEGER NOT NULL DEFAULT 1,
                custom_keywords_json TEXT NOT NULL DEFAULT '[]',
                config_json TEXT NOT NULL DEFAULT '{}',
                source_type TEXT NOT NULL DEFAULT 'builtin',
                installed_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS plugin_kv_storage (
                plugin_id TEXT NOT NULL,
                key TEXT NOT NULL,
                value_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (plugin_id, key)
            );

            CREATE TABLE IF NOT EXISTS clipboard_items (
                id TEXT PRIMARY KEY,
                content_type TEXT NOT NULL,
                text_content TEXT,
                image_path TEXT,
                content_hash TEXT NOT NULL UNIQUE,
                preview TEXT NOT NULL,
                byte_size INTEGER NOT NULL DEFAULT 0,
                pinned INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_clipboard_updated ON clipboard_items(pinned DESC, updated_at DESC);

            CREATE TABLE IF NOT EXISTS app_entries (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                keywords TEXT NOT NULL DEFAULT '',
                exec_path TEXT NOT NULL,
                target_path TEXT,
                args TEXT,
                working_dir TEXT,
                icon_path TEXT,
                source TEXT NOT NULL,
                root_dir TEXT,
                updated_at INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_app_source ON app_entries(source);

            CREATE TABLE IF NOT EXISTS app_overrides (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                keywords TEXT NOT NULL DEFAULT '',
                exec_path TEXT NOT NULL,
                args TEXT,
                working_dir TEXT,
                icon_path TEXT,
                hidden INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS usage_stats (
                item_key TEXT PRIMARY KEY,
                plugin_id TEXT NOT NULL,
                launch_count INTEGER NOT NULL DEFAULT 1,
                last_used_at INTEGER NOT NULL
            );
            ",
        )?;
        // Lightweight schema migrations for existing databases
        let app_cols: Vec<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(app_entries)")?;
            let cols = stmt
                .query_map([], |row| row.get::<_, String>(1))?
                .filter_map(|r| r.ok())
                .collect();
            cols
        };
        if !app_cols.iter().any(|c| c == "target_path") {
            conn.execute("ALTER TABLE app_entries ADD COLUMN target_path TEXT", [])?;
        }
        if !app_cols.iter().any(|c| c == "root_dir") {
            conn.execute("ALTER TABLE app_entries ADD COLUMN root_dir TEXT", [])?;
        }
        Ok(())
    }

    // --- Settings ---

    pub fn get_settings(&self) -> Result<AppSettings, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'app_settings'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(json) => Ok(serde_json::from_str(&json).unwrap_or_default()),
            None => Ok(AppSettings::default()),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let json = serde_json::to_string(settings)?;
        let now = Utc::now().timestamp_millis();
        conn.execute(
            "INSERT INTO settings (key, value_json, updated_at) VALUES ('app_settings', ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![json, now],
        )?;
        Ok(())
    }

    // --- Plugin states ---

    pub fn get_all_plugin_states(&self) -> Result<Vec<PluginStateRecord>, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT plugin_id, enabled, custom_keywords_json, config_json, source_type, installed_at
             FROM plugin_states ORDER BY installed_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let keywords_str: String = row.get(2)?;
            let config_str: String = row.get(3)?;
            Ok(PluginStateRecord {
                plugin_id: row.get(0)?,
                enabled: row.get::<_, i64>(1)? != 0,
                custom_keywords: serde_json::from_str(&keywords_str).unwrap_or_default(),
                config: serde_json::from_str(&config_str).unwrap_or(Value::Object(Default::default())),
                source_type: row.get(4)?,
                installed_at: row.get(5)?,
            })
        })?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    pub fn upsert_plugin_state(&self, state: &PluginStateRecord) -> Result<(), AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let keywords_json = serde_json::to_string(&state.custom_keywords)?;
        let config_json = serde_json::to_string(&state.config)?;
        let installed_at = if state.installed_at > 0 {
            state.installed_at
        } else {
            Utc::now().timestamp_millis()
        };
        conn.execute(
            "INSERT INTO plugin_states (plugin_id, enabled, custom_keywords_json, config_json, source_type, installed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(plugin_id) DO UPDATE SET
               enabled = excluded.enabled,
               custom_keywords_json = excluded.custom_keywords_json,
               config_json = excluded.config_json,
               source_type = excluded.source_type",
            params![
                state.plugin_id,
                if state.enabled { 1 } else { 0 },
                keywords_json,
                config_json,
                state.source_type,
                installed_at
            ],
        )?;
        Ok(())
    }

    pub fn set_plugin_enabled(&self, plugin_id: &str, enabled: bool, source_type: &str) -> Result<(), AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let now = Utc::now().timestamp_millis();
        conn.execute(
            "INSERT INTO plugin_states (plugin_id, enabled, custom_keywords_json, config_json, source_type, installed_at)
             VALUES (?1, ?2, '[]', '{}', ?3, ?4)
             ON CONFLICT(plugin_id) DO UPDATE SET enabled = excluded.enabled",
            params![plugin_id, if enabled { 1 } else { 0 }, source_type, now],
        )?;
        Ok(())
    }

    pub fn delete_plugin_state(&self, plugin_id: &str) -> Result<(), AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        conn.execute("DELETE FROM plugin_states WHERE plugin_id = ?1", params![plugin_id])?;
        conn.execute("DELETE FROM plugin_kv_storage WHERE plugin_id = ?1", params![plugin_id])?;
        Ok(())
    }

    pub fn get_plugin_config(&self, plugin_id: &str) -> Result<Value, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT config_json FROM plugin_states WHERE plugin_id = ?1",
                params![plugin_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(raw
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(|| Value::Object(Default::default())))
    }

    // --- Plugin KV Storage ---

    pub fn plugin_kv_get(&self, plugin_id: &str, key: &str) -> Result<Option<Value>, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM plugin_kv_storage WHERE plugin_id = ?1 AND key = ?2",
                params![plugin_id, key],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(s) => Ok(Some(serde_json::from_str(&s)?)),
            None => Ok(None),
        }
    }

    pub fn plugin_kv_set(&self, plugin_id: &str, key: &str, value: &Value) -> Result<(), AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let json = serde_json::to_string(value)?;
        let now = Utc::now().timestamp_millis();
        conn.execute(
            "INSERT INTO plugin_kv_storage (plugin_id, key, value_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(plugin_id, key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![plugin_id, key, json, now],
        )?;
        Ok(())
    }

    pub fn plugin_kv_remove(&self, plugin_id: &str, key: &str) -> Result<(), AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        conn.execute(
            "DELETE FROM plugin_kv_storage WHERE plugin_id = ?1 AND key = ?2",
            params![plugin_id, key],
        )?;
        Ok(())
    }

    // --- Clipboard ---

    pub fn upsert_clipboard_item(&self, item: &ClipboardItem, max_items: usize) -> Result<Vec<String>, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        conn.execute(
            "INSERT INTO clipboard_items (id, content_type, text_content, image_path, content_hash, preview, byte_size, pinned, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(content_hash) DO UPDATE SET updated_at = excluded.updated_at",
            params![
                item.id,
                item.content_type,
                item.text_content,
                item.image_path,
                item.content_hash,
                item.preview,
                item.byte_size,
                if item.pinned { 1 } else { 0 },
                item.created_at,
                item.updated_at
            ],
        )?;

        // Prune unpinned items beyond max_items and return pruned image paths for cleanup
        let mut stmt = conn.prepare(
            "SELECT id, image_path FROM clipboard_items
             WHERE pinned = 0
             ORDER BY updated_at DESC
             LIMIT -1 OFFSET ?1",
        )?;
        let to_prune: Vec<(String, Option<String>)> = stmt
            .query_map(params![max_items as i64], |row| Ok((row.get(0)?, row.get(1)?)))?
            .filter_map(|r| r.ok())
            .collect();
        drop(stmt);

        let mut pruned_images = Vec::new();
        for (id, img) in to_prune {
            conn.execute("DELETE FROM clipboard_items WHERE id = ?1", params![id])?;
            if let Some(p) = img {
                pruned_images.push(p);
            }
        }
        Ok(pruned_images)
    }

    pub fn list_clipboard_items(&self, query: Option<&str>, content_type: Option<&str>, limit: usize) -> Result<Vec<ClipboardItem>, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let mut sql = String::from(
            "SELECT id, content_type, text_content, image_path, content_hash, preview, byte_size, pinned, created_at, updated_at
             FROM clipboard_items WHERE 1=1",
        );
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

        if let Some(ct) = content_type {
            if ct == "pinned" {
                sql.push_str(" AND pinned = 1");
            } else if ct == "text" || ct == "image" {
                sql.push_str(" AND content_type = ?");
                args.push(Box::new(ct.to_string()));
            }
        }

        if let Some(q) = query {
            let trimmed = q.trim();
            if !trimmed.is_empty() {
                sql.push_str(" AND (LOWER(preview) LIKE ? OR LOWER(COALESCE(text_content, '')) LIKE ?)");
                let pattern = format!("%{}%", trimmed.to_lowercase());
                args.push(Box::new(pattern.clone()));
                args.push(Box::new(pattern));
            }
        }

        sql.push_str(" ORDER BY pinned DESC, updated_at DESC LIMIT ?");
        args.push(Box::new(limit as i64));

        let mut stmt = conn.prepare(&sql)?;
        let params_refs: Vec<&dyn rusqlite::ToSql> = args.iter().map(|b| b.as_ref()).collect();
        let rows = stmt.query_map(params_refs.as_slice(), |row| {
            Ok(ClipboardItem {
                id: row.get(0)?,
                content_type: row.get(1)?,
                text_content: row.get(2)?,
                image_path: row.get(3)?,
                content_hash: row.get(4)?,
                preview: row.get(5)?,
                byte_size: row.get(6)?,
                pinned: row.get::<_, i64>(7)? != 0,
                created_at: row.get(8)?,
                updated_at: row.get(9)?,
            })
        })?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn get_clipboard_item(&self, id: &str) -> Result<Option<ClipboardItem>, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let item = conn
            .query_row(
                "SELECT id, content_type, text_content, image_path, content_hash, preview, byte_size, pinned, created_at, updated_at
                 FROM clipboard_items WHERE id = ?1",
                params![id],
                |row| {
                    Ok(ClipboardItem {
                        id: row.get(0)?,
                        content_type: row.get(1)?,
                        text_content: row.get(2)?,
                        image_path: row.get(3)?,
                        content_hash: row.get(4)?,
                        preview: row.get(5)?,
                        byte_size: row.get(6)?,
                        pinned: row.get::<_, i64>(7)? != 0,
                        created_at: row.get(8)?,
                        updated_at: row.get(9)?,
                    })
                },
            )
            .optional()?;
        Ok(item)
    }

    pub fn toggle_pin_clipboard_item(&self, id: &str) -> Result<bool, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let current: i64 = conn.query_row(
            "SELECT pinned FROM clipboard_items WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )?;
        let next = if current == 0 { 1 } else { 0 };
        conn.execute(
            "UPDATE clipboard_items SET pinned = ?1 WHERE id = ?2",
            params![next, id],
        )?;
        Ok(next != 0)
    }

    pub fn delete_clipboard_item(&self, id: &str) -> Result<Option<String>, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let image_path: Option<String> = conn
            .query_row(
                "SELECT image_path FROM clipboard_items WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        conn.execute("DELETE FROM clipboard_items WHERE id = ?1", params![id])?;
        Ok(image_path)
    }

    pub fn clear_unpinned_clipboard_items(&self) -> Result<Vec<String>, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let mut stmt = conn.prepare("SELECT image_path FROM clipboard_items WHERE pinned = 0 AND image_path IS NOT NULL")?;
        let images: Vec<String> = stmt
            .query_map([], |row| row.get(0))?
            .filter_map(|r| r.ok())
            .collect();
        drop(stmt);
        conn.execute("DELETE FROM clipboard_items WHERE pinned = 0", [])?;
        Ok(images)
    }

    // --- App Entries ---

    pub fn replace_scanned_apps(&self, entries: &[AppEntry]) -> Result<(), AppError> {
        let mut conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM app_entries WHERE source != 'manual'", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO app_entries (id, name, keywords, exec_path, target_path, args, working_dir, icon_path, source, root_dir, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )?;
            for entry in entries {
                stmt.execute(params![
                    entry.id,
                    entry.name,
                    entry.keywords,
                    entry.exec_path,
                    entry.target_path,
                    entry.args,
                    entry.working_dir,
                    entry.icon_path,
                    entry.source,
                    entry.root_dir,
                    entry.updated_at
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_manual_app(&self, entry: &AppEntry) -> Result<(), AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        conn.execute(
            "INSERT OR REPLACE INTO app_entries (id, name, keywords, exec_path, target_path, args, working_dir, icon_path, source, root_dir, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'manual', ?9, ?10)",
            params![
                entry.id,
                entry.name,
                entry.keywords,
                entry.exec_path,
                entry.target_path,
                entry.args,
                entry.working_dir,
                entry.icon_path,
                entry.root_dir,
                entry.updated_at
            ],
        )?;
        Ok(())
    }

    pub fn delete_manual_app(&self, id: &str) -> Result<(), AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        conn.execute(
            "DELETE FROM app_entries WHERE id = ?1 AND source = 'manual'",
            params![id],
        )?;
        conn.execute("DELETE FROM app_overrides WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn get_raw_app(&self, id: &str) -> Result<Option<AppEntry>, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let item = conn
            .query_row(
                "SELECT id, name, keywords, exec_path, target_path, args, working_dir, icon_path, source, root_dir, updated_at
                 FROM app_entries WHERE id = ?1",
                params![id],
                |row| {
                    Ok(AppEntry {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        keywords: row.get(2)?,
                        exec_path: row.get(3)?,
                        target_path: row.get(4)?,
                        args: row.get(5)?,
                        working_dir: row.get(6)?,
                        icon_path: row.get(7)?,
                        source: row.get(8)?,
                        root_dir: row.get(9)?,
                        hidden: false,
                        customized: false,
                        updated_at: row.get(10)?,
                    })
                },
            )
            .optional()?;
        Ok(item)
    }

    pub fn get_app(&self, id: &str) -> Result<Option<AppEntry>, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let item = conn
            .query_row(
                "SELECT
                    a.id,
                    COALESCE(o.name, a.name),
                    COALESCE(o.keywords, a.keywords),
                    COALESCE(o.exec_path, a.exec_path),
                    a.target_path,
                    CASE WHEN o.id IS NOT NULL THEN o.args ELSE a.args END,
                    CASE WHEN o.id IS NOT NULL THEN o.working_dir ELSE a.working_dir END,
                    COALESCE(o.icon_path, a.icon_path),
                    a.source,
                    a.root_dir,
                    COALESCE(o.hidden, 0),
                    CASE WHEN o.id IS NOT NULL THEN 1 ELSE 0 END,
                    COALESCE(o.updated_at, a.updated_at)
                 FROM app_entries a
                 LEFT JOIN app_overrides o ON a.id = o.id
                 WHERE a.id = ?1",
                params![id],
                |row| {
                    Ok(AppEntry {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        keywords: row.get(2)?,
                        exec_path: row.get(3)?,
                        target_path: row.get(4)?,
                        args: row.get(5)?,
                        working_dir: row.get(6)?,
                        icon_path: row.get(7)?,
                        source: row.get(8)?,
                        root_dir: row.get(9)?,
                        hidden: row.get::<_, i64>(10)? != 0,
                        customized: row.get::<_, i64>(11)? != 0,
                        updated_at: row.get(12)?,
                    })
                },
            )
            .optional()?;
        Ok(item)
    }

    pub fn upsert_app_override(
        &self,
        id: &str,
        name: &str,
        keywords: &str,
        exec_path: &str,
        args: Option<&str>,
        working_dir: Option<&str>,
        icon_path: Option<&str>,
        hidden: bool,
        updated_at: i64,
    ) -> Result<(), AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        conn.execute(
            "INSERT OR REPLACE INTO app_overrides (id, name, keywords, exec_path, args, working_dir, icon_path, hidden, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                name,
                keywords,
                exec_path,
                args,
                working_dir,
                icon_path,
                if hidden { 1 } else { 0 },
                updated_at
            ],
        )?;
        Ok(())
    }

    pub fn delete_app_override(&self, id: &str) -> Result<(), AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        conn.execute("DELETE FROM app_overrides WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Raw scanned & manual entries without user overrides, used for change detection during scans.
    pub fn list_raw_apps(&self) -> Result<Vec<AppEntry>, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT id, name, keywords, exec_path, target_path, args, working_dir, icon_path, source, root_dir, updated_at
             FROM app_entries ORDER BY name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(AppEntry {
                id: row.get(0)?,
                name: row.get(1)?,
                keywords: row.get(2)?,
                exec_path: row.get(3)?,
                target_path: row.get(4)?,
                args: row.get(5)?,
                working_dir: row.get(6)?,
                icon_path: row.get(7)?,
                source: row.get(8)?,
                root_dir: row.get(9)?,
                hidden: false,
                customized: false,
                updated_at: row.get(10)?,
            })
        })?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn list_apps(&self) -> Result<Vec<AppEntry>, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT
                a.id,
                COALESCE(o.name, a.name),
                COALESCE(o.keywords, a.keywords),
                COALESCE(o.exec_path, a.exec_path),
                a.target_path,
                CASE WHEN o.id IS NOT NULL THEN o.args ELSE a.args END,
                CASE WHEN o.id IS NOT NULL THEN o.working_dir ELSE a.working_dir END,
                COALESCE(o.icon_path, a.icon_path),
                a.source,
                a.root_dir,
                COALESCE(o.hidden, 0),
                CASE WHEN o.id IS NOT NULL THEN 1 ELSE 0 END,
                COALESCE(o.updated_at, a.updated_at)
             FROM app_entries a
             LEFT JOIN app_overrides o ON a.id = o.id
             ORDER BY COALESCE(o.name, a.name) COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(AppEntry {
                id: row.get(0)?,
                name: row.get(1)?,
                keywords: row.get(2)?,
                exec_path: row.get(3)?,
                target_path: row.get(4)?,
                args: row.get(5)?,
                working_dir: row.get(6)?,
                icon_path: row.get(7)?,
                source: row.get(8)?,
                root_dir: row.get(9)?,
                hidden: row.get::<_, i64>(10)? != 0,
                customized: row.get::<_, i64>(11)? != 0,
                updated_at: row.get(12)?,
            })
        })?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    // --- Usage Stats (Frecency) ---

    pub fn record_usage(&self, item_key: &str, plugin_id: &str) -> Result<(), AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let now = Utc::now().timestamp_millis();
        conn.execute(
            "INSERT INTO usage_stats (item_key, plugin_id, launch_count, last_used_at)
             VALUES (?1, ?2, 1, ?3)
             ON CONFLICT(item_key) DO UPDATE SET
               launch_count = launch_count + 1,
               last_used_at = excluded.last_used_at",
            params![item_key, plugin_id, now],
        )?;
        Ok(())
    }

    pub fn list_usage_stats(&self) -> Result<Vec<UsageStat>, AppError> {
        let conn = self.conn.lock().map_err(|e| AppError::Internal(e.to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT item_key, plugin_id, launch_count, last_used_at FROM usage_stats",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(UsageStat {
                item_key: row.get(0)?,
                plugin_id: row.get(1)?,
                launch_count: row.get(2)?,
                last_used_at: row.get(3)?,
            })
        })?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }
}
