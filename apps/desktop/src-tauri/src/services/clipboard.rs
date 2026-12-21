use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arboard::{Clipboard, ImageData};
use chrono::Utc;
use image::{ImageBuffer, Rgba};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use uuid::Uuid;

use crate::db::Database;
use crate::error::AppError;
use crate::models::ClipboardItem;

const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
const MAX_IMAGE_BYTES: usize = 24 * 1024 * 1024;

pub struct ClipboardService {
    db: Arc<Database>,
    images_dir: PathBuf,
    last_hash: Arc<Mutex<String>>,
    /// Persistent clipboard handle kept alive across writes so Linux X11 selection
    /// ownership is not dropped immediately after setting text or image data.
    writer_clipboard: Mutex<Option<Clipboard>>,
}

impl ClipboardService {
    pub fn new(db: Arc<Database>, images_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&images_dir);
        Self {
            db,
            images_dir,
            last_hash: Arc::new(Mutex::new(String::new())),
            writer_clipboard: Mutex::new(None),
        }
    }

    fn with_writer_clipboard<T>(
        &self,
        mut f: impl FnMut(&mut Clipboard) -> Result<T, arboard::Error>,
    ) -> Result<T, AppError> {
        let mut guard = self
            .writer_clipboard
            .lock()
            .map_err(|e| AppError::Clipboard(e.to_string()))?;
        if guard.is_none() {
            *guard = Some(Clipboard::new().map_err(|e| AppError::Clipboard(e.to_string()))?);
        }
        let res = f(guard.as_mut().unwrap());
        match res {
            Ok(val) => Ok(val),
            Err(_) => {
                // Re-initialize once in case the display server session restarted
                *guard = Some(Clipboard::new().map_err(|e| AppError::Clipboard(e.to_string()))?);
                f(guard.as_mut().unwrap()).map_err(|e| AppError::Clipboard(e.to_string()))
            }
        }
    }

    pub fn start_watcher(&self, app_handle: AppHandle) {
        let db = Arc::clone(&self.db);
        let images_dir = self.images_dir.clone();
        let last_hash = Arc::clone(&self.last_hash);

        std::thread::spawn(move || {
            let mut clipboard: Option<Clipboard> = None;
            #[cfg(target_os = "macos")]
            let mut last_change_count: Option<isize> = None;
            #[cfg(target_os = "windows")]
            let mut last_seq_num: Option<u32> = None;

            loop {
                std::thread::sleep(Duration::from_millis(550));

                // Check whether clipboard plugin is enabled
                if !is_clipboard_plugin_enabled(&db) {
                    continue;
                }

                // Skip opening/hashing clipboard if the OS sequence/change counter did not advance
                #[cfg(target_os = "macos")]
                {
                    let count = crate::platform::macos::pasteboard_change_count();
                    if last_change_count == Some(count) {
                        continue;
                    }
                    last_change_count = Some(count);
                }
                #[cfg(target_os = "windows")]
                {
                    let seq = crate::platform::windows::clipboard_sequence_number();
                    if seq != 0 && last_seq_num == Some(seq) {
                        continue;
                    }
                    last_seq_num = Some(seq);
                }

                if clipboard.is_none() {
                    match Clipboard::new() {
                        Ok(cb) => clipboard = Some(cb),
                        Err(_) => {
                            // Display server or clipboard portal may still be initializing; back off and retry
                            std::thread::sleep(Duration::from_secs(2));
                            continue;
                        }
                    }
                }
                let cb = clipboard.as_mut().unwrap();

                let max_items = get_clipboard_max_items(&db);

                // 1. Check text first
                if let Ok(text) = cb.get_text() {
                    if !text.trim().is_empty() && text.len() <= MAX_TEXT_BYTES {
                        let hash = sha256_bytes(b"text:", text.as_bytes());
                        let changed = {
                            let mut guard = last_hash.lock().unwrap_or_else(|e| e.into_inner());
                            if *guard == hash {
                                false
                            } else {
                                *guard = hash.clone();
                                true
                            }
                        };
                        if changed {
                            let now = Utc::now().timestamp_millis();
                            let preview = make_text_preview(&text);
                            let item = ClipboardItem {
                                id: Uuid::new_v4().to_string(),
                                content_type: "text".to_string(),
                                byte_size: text.len() as i64,
                                text_content: Some(text),
                                image_path: None,
                                content_hash: hash,
                                preview,
                                pinned: false,
                                created_at: now,
                                updated_at: now,
                            };
                            if let Ok(pruned) = db.upsert_clipboard_item(&item, max_items) {
                                remove_files(&pruned);
                                let _ = app_handle.emit("xstarter://clipboard-updated", ());
                            }
                        }
                        continue;
                    }
                }

                // 2. Check image
                if let Ok(img) = cb.get_image() {
                    if img.width > 0 && img.height > 0 && img.bytes.len() <= MAX_IMAGE_BYTES {
                        let hash = sha256_bytes(b"img:", &img.bytes);
                        let changed = {
                            let mut guard = last_hash.lock().unwrap_or_else(|e| e.into_inner());
                            if *guard == hash {
                                false
                            } else {
                                *guard = hash.clone();
                                true
                            }
                        };
                        if changed {
                            let img_path = images_dir.join(format!("{}.png", &hash[..24]));
                            let saved = if img_path.exists() {
                                true
                            } else if let Some(buf) = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(
                                img.width as u32,
                                img.height as u32,
                                img.bytes.into_owned(),
                            ) {
                                buf.save(&img_path).is_ok()
                            } else {
                                false
                            };

                            if saved {
                                let byte_size = std::fs::metadata(&img_path)
                                    .map(|m| m.len() as i64)
                                    .unwrap_or(0);
                                let now = Utc::now().timestamp_millis();
                                let item = ClipboardItem {
                                    id: Uuid::new_v4().to_string(),
                                    content_type: "image".to_string(),
                                    text_content: None,
                                    image_path: Some(img_path.to_string_lossy().to_string()),
                                    content_hash: hash,
                                    preview: format!("图片 {}×{}", img.width, img.height),
                                    byte_size,
                                    pinned: false,
                                    created_at: now,
                                    updated_at: now,
                                };
                                if let Ok(pruned) = db.upsert_clipboard_item(&item, max_items) {
                                    remove_files(&pruned);
                                    let _ = app_handle.emit("xstarter://clipboard-updated", ());
                                }
                            }
                        }
                    }
                }
            }
        });
    }

    pub fn write_text(&self, text: &str) -> Result<(), AppError> {
        self.with_writer_clipboard(|cb| cb.set_text(text.to_string()))?;
        let hash = sha256_bytes(b"text:", text.as_bytes());
        if let Ok(mut guard) = self.last_hash.lock() {
            *guard = hash;
        }
        Ok(())
    }

    pub fn read_text(&self) -> Result<String, AppError> {
        self.with_writer_clipboard(|cb| cb.get_text())
    }

    pub fn write_image_file(&self, image_path: &Path) -> Result<(), AppError> {
        let dyn_img = image::open(image_path)
            .map_err(|e| AppError::Clipboard(format!("Failed to read image: {e}")))?;
        let rgba = dyn_img.to_rgba8();
        let (width, height) = rgba.dimensions();
        let raw = rgba.into_raw();
        let hash = sha256_bytes(b"img:", &raw);
        self.with_writer_clipboard(|cb| {
            let img_data = ImageData {
                width: width as usize,
                height: height as usize,
                bytes: Cow::Borrowed(&raw),
            };
            cb.set_image(img_data)
        })?;
        if let Ok(mut guard) = self.last_hash.lock() {
            *guard = hash;
        }
        Ok(())
    }

    pub fn select_item(&self, id: &str) -> Result<(), AppError> {
        let item = self
            .db
            .get_clipboard_item(id)?
            .ok_or_else(|| AppError::NotFound(format!("Clipboard item {id}")))?;
        match item.content_type.as_str() {
            "text" => {
                if let Some(text) = item.text_content {
                    self.write_text(&text)?;
                }
            }
            "image" => {
                if let Some(path) = item.image_path {
                    self.write_image_file(Path::new(&path))?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn get_clipboard_max_items(db: &Database) -> usize {
    db.get_plugin_config("builtin.clipboard")
        .ok()
        .and_then(|cfg| cfg.get("maxItems").and_then(|v| v.as_u64()))
        .map(|n| (n as usize).clamp(20, 5000))
        .unwrap_or(500)
}

fn is_clipboard_plugin_enabled(db: &Database) -> bool {
    let Ok(states) = db.get_all_plugin_states() else {
        return true;
    };
    match states.into_iter().find(|s| s.plugin_id == "builtin.clipboard") {
        Some(st) => st.enabled,
        None => true,
    }
}

fn sha256_bytes(prefix: &[u8], data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(prefix);
    hasher.update(data);
    hex::encode(hasher.finalize())
}

fn make_text_preview(text: &str) -> String {
    let single_line = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = single_line.chars();
    let preview: String = chars.by_ref().take(180).collect();
    if chars.next().is_some() {
        format!("{preview}…")
    } else {
        preview
    }
}

pub fn remove_files(paths: &[String]) {
    for p in paths {
        let _ = std::fs::remove_file(p);
    }
}
