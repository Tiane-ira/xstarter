use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use tauri::{AppHandle, Emitter};
use uuid::Uuid;

use crate::db::Database;
use crate::error::AppError;
use crate::models::{AppEntry, ManualAppInput, UpdateAppEntryInput};
use crate::platform::PlatformAdapter;
use crate::APPLICATION_PLUGIN_ID;

const WATCH_POLL_INTERVAL: Duration = Duration::from_secs(5);
const WATCH_SETTLE_INTERVAL: Duration = Duration::from_secs(2);
const WATCH_MAX_SETTLE_CYCLES: u8 = 3;
// Safety-net full check for OS/registry-only app changes not reflected in watched folders
const FALLBACK_REFRESH_INTERVAL: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
struct RefreshState {
    last_fingerprint: Option<String>,
    last_refresh_at: Option<Instant>,
}

struct PendingChange {
    fingerprint: String,
    since: Instant,
    cycles: u8,
}

#[derive(Debug, PartialEq, Eq)]
enum PollOutcome {
    Idle,
    Settling(Duration),
    Refreshed(bool),
}

pub struct AppScannerService {
    db: Arc<Database>,
    platform: Arc<Box<dyn PlatformAdapter>>,
    icon_cache_dir: PathBuf,
    refresh_lock: Mutex<()>,
    refresh_state: Mutex<RefreshState>,
    wake: Arc<(Mutex<bool>, Condvar)>,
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
            refresh_lock: Mutex::new(()),
            refresh_state: Mutex::new(RefreshState::default()),
            wake: Arc::new((Mutex::new(false), Condvar::new())),
        }
    }

    pub fn list_cached(&self) -> Result<Vec<AppEntry>, AppError> {
        self.db.list_apps()
    }

    pub fn refresh_index(&self) -> Result<Vec<AppEntry>, AppError> {
        let _guard = self.refresh_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (scanned, fp_before) = self.scan_all_sources()?;
        self.db.replace_scanned_apps(&scanned)?;
        self.record_refresh_state(fp_before);
        self.db.list_apps()
    }

    pub fn refresh_index_if_changed(&self) -> Result<bool, AppError> {
        let _guard = self.refresh_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (scanned, fp_before) = self.scan_all_sources()?;
        let cached = self.db.list_raw_apps()?;
        let changed = scanned_signature(&scanned) != scanned_signature(&cached);
        if changed {
            self.db.replace_scanned_apps(&scanned)?;
        }
        self.record_refresh_state(fp_before);
        Ok(changed)
    }

    /// Wake the background watcher immediately (e.g. when the launcher opens or plugin config changes).
    pub fn notify_check_now(&self) {
        let (lock, cvar) = &*self.wake;
        if let Ok(mut requested) = lock.lock() {
            *requested = true;
            cvar.notify_one();
        }
    }

    pub fn start_watcher(self: &Arc<Self>, app_handle: AppHandle) {
        let service = Arc::clone(self);
        std::thread::spawn(move || {
            if service.is_plugin_enabled() && service.refresh_index().is_ok() {
                let _ = app_handle.emit("xstarter://apps-updated", ());
            }

            let mut pending: Option<PendingChange> = None;
            loop {
                let outcome = service.poll_watcher_step(
                    &mut pending,
                    Instant::now(),
                    WATCH_SETTLE_INTERVAL,
                    FALLBACK_REFRESH_INTERVAL,
                );
                let wait_for = match outcome {
                    PollOutcome::Settling(rem) => rem,
                    PollOutcome::Refreshed(changed) => {
                        if changed {
                            let _ = app_handle.emit("xstarter://apps-updated", ());
                        }
                        WATCH_POLL_INTERVAL
                    }
                    PollOutcome::Idle => WATCH_POLL_INTERVAL,
                };

                let (lock, cvar) = &*service.wake;
                let mut requested = lock.lock().unwrap_or_else(|e| e.into_inner());
                if !*requested {
                    let (g, _) = cvar
                        .wait_timeout(requested, wait_for)
                        .unwrap_or_else(|e| e.into_inner());
                    requested = g;
                }
                *requested = false;
            }
        });
    }

    fn poll_watcher_step(
        &self,
        pending: &mut Option<PendingChange>,
        now: Instant,
        settle_interval: Duration,
        fallback_interval: Duration,
    ) -> PollOutcome {
        if !self.is_plugin_enabled() {
            *pending = None;
            return PollOutcome::Idle;
        }

        let current_fp = self.current_fingerprint();
        let (last_fp, last_refresh_at) = {
            let st = self.refresh_state.lock().unwrap_or_else(|e| e.into_inner());
            (st.last_fingerprint.clone(), st.last_refresh_at)
        };

        if last_fp.is_none() {
            *pending = None;
            return match self.refresh_index_if_changed() {
                Ok(changed) => PollOutcome::Refreshed(changed),
                Err(_) => PollOutcome::Idle,
            };
        }

        if last_fp.as_deref() != Some(current_fp.as_str()) {
            if let Some(p) = pending.as_ref() {
                if p.fingerprint == current_fp {
                    let elapsed = now.saturating_duration_since(p.since);
                    if elapsed >= settle_interval {
                        *pending = None;
                        return match self.refresh_index_if_changed() {
                            Ok(changed) => PollOutcome::Refreshed(changed),
                            Err(_) => PollOutcome::Idle,
                        };
                    }
                    return PollOutcome::Settling(settle_interval - elapsed);
                }
            }

            let next_cycles = pending.as_ref().map(|p| p.cycles + 1).unwrap_or(1);
            if next_cycles > WATCH_MAX_SETTLE_CYCLES {
                *pending = None;
                return match self.refresh_index_if_changed() {
                    Ok(changed) => PollOutcome::Refreshed(changed),
                    Err(_) => PollOutcome::Idle,
                };
            }

            *pending = Some(PendingChange {
                fingerprint: current_fp,
                since: now,
                cycles: next_cycles,
            });
            return PollOutcome::Settling(settle_interval);
        }

        *pending = None;
        let fallback_due = last_refresh_at
            .map(|t| now.saturating_duration_since(t) >= fallback_interval)
            .unwrap_or(true);
        if fallback_due {
            return match self.refresh_index_if_changed() {
                Ok(changed) => PollOutcome::Refreshed(changed),
                Err(_) => PollOutcome::Idle,
            };
        }

        PollOutcome::Idle
    }

    fn scan_all_sources(&self) -> Result<(Vec<AppEntry>, String), AppError> {
        let custom_dirs = self.get_custom_scan_dirs();
        // Capture fingerprint BEFORE scanning so edits made mid-scan are caught on the next cycle.
        let fp_before = self.platform.app_sources_fingerprint(&custom_dirs);
        let mut scanned = self.platform.scan_system_apps(&self.icon_cache_dir)?;

        let mut custom_entries = Vec::new();
        for dir in &custom_dirs {
            if let Ok(extra) = self.platform.scan_custom_directory(dir, &self.icon_cache_dir) {
                custom_entries.extend(extra);
            }
        }

        // If an executable lives in a user-configured custom dir, prefer that entry over
        // a registry-discovered duplicate pointing to the exact same path.
        if !custom_entries.is_empty() {
            let custom_targets: HashSet<String> = custom_entries
                .iter()
                .map(|e| normalized_exec_key(e.target_path.as_deref().unwrap_or(&e.exec_path)))
                .collect();
            scanned.retain(|e| {
                e.source != "registry"
                    || !custom_targets.contains(&normalized_exec_key(
                        e.target_path.as_deref().unwrap_or(&e.exec_path),
                    ))
            });
            scanned.extend(custom_entries);
        }

        Ok((scanned, fp_before))
    }

    fn current_fingerprint(&self) -> String {
        let custom_dirs = self.get_custom_scan_dirs();
        self.platform.app_sources_fingerprint(&custom_dirs)
    }

    fn record_refresh_state(&self, fingerprint: String) {
        let mut st = self.refresh_state.lock().unwrap_or_else(|e| e.into_inner());
        st.last_fingerprint = Some(fingerprint);
        st.last_refresh_at = Some(Instant::now());
    }

    fn is_plugin_enabled(&self) -> bool {
        let Ok(states) = self.db.get_all_plugin_states() else {
            return true;
        };
        match states.into_iter().find(|s| s.plugin_id == APPLICATION_PLUGIN_ID) {
            Some(st) => st.enabled,
            None => true,
        }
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
            root_dir: None,
            hidden: false,
            customized: false,
            updated_at: Utc::now().timestamp_millis(),
        };
        self.db.upsert_manual_app(&entry)?;
        Ok(entry)
    }

    pub fn update_app_entry(&self, input: UpdateAppEntryInput) -> Result<AppEntry, AppError> {
        let id = input.id.trim().to_string();
        let name = input.name.trim().to_string();
        let exec_path = input.exec_path.trim().to_string();
        if id.is_empty() || name.is_empty() || exec_path.is_empty() {
            return Err(AppError::Platform(
                "Name and executable path are required".to_string(),
            ));
        }

        let existing = self
            .db
            .get_raw_app(&id)?
            .ok_or_else(|| AppError::NotFound(format!("App entry not found: {id}")))?;

        let keywords = input.keywords.unwrap_or_default().trim().to_string();
        let args = input
            .args
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let working_dir = input
            .working_dir
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let now = Utc::now().timestamp_millis();

        let icon_path = if exec_path != existing.exec_path {
            self.platform
                .extract_icon_to_png(Path::new(&exec_path), &self.icon_cache_dir)
                .or_else(|| existing.icon_path.clone())
        } else {
            existing.icon_path.clone()
        };

        if existing.source == "manual" {
            let updated = AppEntry {
                id: existing.id.clone(),
                name: name.clone(),
                keywords: keywords.clone(),
                exec_path: exec_path.clone(),
                target_path: existing.target_path.clone(),
                args: args.clone(),
                working_dir: working_dir.clone(),
                icon_path: icon_path.clone(),
                source: "manual".to_string(),
                root_dir: existing.root_dir.clone(),
                hidden: input.hidden,
                customized: false,
                updated_at: now,
            };
            self.db.upsert_manual_app(&updated)?;
            if input.hidden {
                self.db.upsert_app_override(
                    &id,
                    &name,
                    &keywords,
                    &exec_path,
                    args.as_deref(),
                    working_dir.as_deref(),
                    icon_path.as_deref(),
                    true,
                    now,
                )?;
            } else {
                self.db.delete_app_override(&id)?;
            }
        } else {
            let unchanged = name == existing.name
                && keywords == existing.keywords
                && exec_path == existing.exec_path
                && args == existing.args
                && working_dir == existing.working_dir
                && !input.hidden;
            if unchanged {
                self.db.delete_app_override(&id)?;
            } else {
                self.db.upsert_app_override(
                    &id,
                    &name,
                    &keywords,
                    &exec_path,
                    args.as_deref(),
                    working_dir.as_deref(),
                    icon_path.as_deref(),
                    input.hidden,
                    now,
                )?;
            }
        }

        self.db
            .get_app(&id)?
            .ok_or_else(|| AppError::NotFound(format!("App entry not found: {id}")))
    }

    pub fn reset_app_entry(&self, id: &str) -> Result<Option<AppEntry>, AppError> {
        self.db.delete_app_override(id)?;
        self.db.get_app(id)
    }

    pub fn delete_manual_app(&self, id: &str) -> Result<(), AppError> {
        self.db.delete_manual_app(id)
    }

    pub fn launch(&self, exec_path: &str, args: Option<&str>, working_dir: Option<&str>) -> Result<(), AppError> {
        self.platform.launch_app(exec_path, args, working_dir)
    }

    fn get_custom_scan_dirs(&self) -> Vec<PathBuf> {
        let Ok(cfg) = self.db.get_plugin_config(APPLICATION_PLUGIN_ID) else {
            return Vec::new();
        };
        cfg.get("customDirs")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::trim))
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn normalized_exec_key(path: &str) -> String {
    path.trim()
        .trim_matches('"')
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

type ScannedEntryKey<'a> = (
    &'a str,
    &'a str,
    &'a str,
    Option<&'a str>,
    Option<&'a str>,
    Option<&'a str>,
    Option<&'a str>,
    &'a str,
    Option<&'a str>,
);

fn scanned_signature(entries: &[AppEntry]) -> BTreeMap<&str, ScannedEntryKey<'_>> {
    entries
        .iter()
        .filter(|e| e.source != "manual")
        .map(|e| {
            (
                e.id.as_str(),
                (
                    e.name.as_str(),
                    e.keywords.as_str(),
                    e.exec_path.as_str(),
                    e.target_path.as_deref(),
                    e.args.as_deref(),
                    e.working_dir.as_deref(),
                    e.icon_path.as_deref(),
                    e.source.as_str(),
                    e.root_dir.as_deref(),
                ),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::models::SystemCommandKind;

    struct MockPlatformState {
        fingerprint: String,
        apps: Vec<AppEntry>,
    }

    struct MockPlatform {
        state: Arc<Mutex<MockPlatformState>>,
        scan_count: Arc<AtomicUsize>,
    }

    impl PlatformAdapter for MockPlatform {
        fn scan_system_apps(&self, _icon_cache_dir: &Path) -> Result<Vec<AppEntry>, AppError> {
            self.scan_count.fetch_add(1, Ordering::SeqCst);
            Ok(self.state.lock().unwrap().apps.clone())
        }

        fn scan_custom_directory(
            &self,
            _dir: &Path,
            _icon_cache_dir: &Path,
        ) -> Result<Vec<AppEntry>, AppError> {
            Ok(Vec::new())
        }

        fn launch_app(
            &self,
            _exec_path: &str,
            _args: Option<&str>,
            _working_dir: Option<&str>,
        ) -> Result<(), AppError> {
            Ok(())
        }

        fn execute_system_command(&self, _cmd: SystemCommandKind) -> Result<(), AppError> {
            Ok(())
        }

        fn extract_icon_to_png(&self, _target_path: &Path, _icon_cache_dir: &Path) -> Option<String> {
            None
        }

        fn app_sources_fingerprint(&self, _custom_dirs: &[PathBuf]) -> String {
            self.state.lock().unwrap().fingerprint.clone()
        }
    }

    fn sample_app(id: &str, name: &str) -> AppEntry {
        AppEntry {
            id: id.to_string(),
            name: name.to_string(),
            keywords: String::new(),
            exec_path: format!("/apps/{name}"),
            target_path: None,
            args: None,
            working_dir: None,
            icon_path: None,
            source: "start_menu".to_string(),
            root_dir: Some("/apps".to_string()),
            hidden: false,
            customized: false,
            updated_at: Utc::now().timestamp_millis(),
        }
    }

    fn setup_service(
        test_name: &str,
        initial_fp: &str,
        initial_apps: Vec<AppEntry>,
    ) -> (PathBuf, Arc<Database>, Arc<Mutex<MockPlatformState>>, Arc<AtomicUsize>, AppScannerService) {
        let base = std::env::temp_dir().join(format!(
            "xstarter_app_scanner_{test_name}_{}",
            Uuid::new_v4().simple()
        ));
        let db = Arc::new(Database::open(&base.join("test.db")).expect("open temp db"));
        let mock_state = Arc::new(Mutex::new(MockPlatformState {
            fingerprint: initial_fp.to_string(),
            apps: initial_apps,
        }));
        let scan_count = Arc::new(AtomicUsize::new(0));
        let platform: Arc<Box<dyn PlatformAdapter>> = Arc::new(Box::new(MockPlatform {
            state: Arc::clone(&mock_state),
            scan_count: Arc::clone(&scan_count),
        }));
        let service = AppScannerService::new(Arc::clone(&db), platform, base.join("icons"));
        (base, db, mock_state, scan_count, service)
    }

    #[test]
    fn auto_detects_newly_installed_app_after_settle_and_skips_unchanged_polls() {
        let (base, _db, mock_state, scan_count, service) =
            setup_service("settle", "fp_1", vec![sample_app("a1", "Alpha")]);

        let initial = service.refresh_index().expect("initial refresh");
        assert_eq!(initial.len(), 1);
        assert_eq!(scan_count.load(Ordering::SeqCst), 1);

        let mut pending = None;
        let t0 = Instant::now();
        assert_eq!(
            service.poll_watcher_step(&mut pending, t0, Duration::from_secs(2), Duration::from_secs(600)),
            PollOutcome::Idle
        );
        assert_eq!(scan_count.load(Ordering::SeqCst), 1);

        // Simulate installing a new app
        {
            let mut st = mock_state.lock().unwrap();
            st.fingerprint = "fp_2".to_string();
            st.apps.push(sample_app("a2", "Beta"));
        }

        // First observation enters settle window without scanning immediately
        assert_eq!(
            service.poll_watcher_step(&mut pending, t0, Duration::from_secs(2), Duration::from_secs(600)),
            PollOutcome::Settling(Duration::from_secs(2))
        );
        assert_eq!(scan_count.load(Ordering::SeqCst), 1);

        // Early wake before settle elapses keeps waiting for remaining time
        assert_eq!(
            service.poll_watcher_step(
                &mut pending,
                t0 + Duration::from_millis(500),
                Duration::from_secs(2),
                Duration::from_secs(600),
            ),
            PollOutcome::Settling(Duration::from_millis(1500))
        );
        assert_eq!(scan_count.load(Ordering::SeqCst), 1);

        // Once settled, runs scan and persists the new app
        assert_eq!(
            service.poll_watcher_step(
                &mut pending,
                t0 + Duration::from_secs(2),
                Duration::from_secs(2),
                Duration::from_secs(600),
            ),
            PollOutcome::Refreshed(true)
        );
        assert_eq!(scan_count.load(Ordering::SeqCst), 2);
        let cached = service.list_cached().expect("list cached");
        assert_eq!(cached.len(), 2);
        assert!(cached.iter().any(|a| a.name == "Beta"));

        // Periodic fallback runs scan but reports no change when app list is identical
        assert_eq!(
            service.poll_watcher_step(
                &mut pending,
                t0 + Duration::from_secs(700),
                Duration::from_secs(2),
                Duration::from_secs(600),
            ),
            PollOutcome::Refreshed(false)
        );
        assert_eq!(scan_count.load(Ordering::SeqCst), 3);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn watcher_pauses_when_plugin_disabled_and_resumes_on_reenable() {
        let (base, db, mock_state, scan_count, service) =
            setup_service("disabled", "fp_1", vec![sample_app("a1", "Alpha")]);

        service.refresh_index().expect("initial refresh");
        db.set_plugin_enabled(APPLICATION_PLUGIN_ID, false, "builtin")
            .expect("disable plugin");

        {
            let mut st = mock_state.lock().unwrap();
            st.fingerprint = "fp_2".to_string();
            st.apps.push(sample_app("a2", "Gamma"));
        }

        let mut pending = None;
        let t0 = Instant::now();
        assert_eq!(
            service.poll_watcher_step(&mut pending, t0, Duration::from_secs(2), Duration::from_secs(600)),
            PollOutcome::Idle
        );
        assert_eq!(scan_count.load(Ordering::SeqCst), 1);

        db.set_plugin_enabled(APPLICATION_PLUGIN_ID, true, "builtin")
            .expect("re-enable plugin");
        assert_eq!(
            service.poll_watcher_step(&mut pending, t0, Duration::from_secs(2), Duration::from_secs(600)),
            PollOutcome::Settling(Duration::from_secs(2))
        );
        assert_eq!(
            service.poll_watcher_step(
                &mut pending,
                t0 + Duration::from_secs(2),
                Duration::from_secs(2),
                Duration::from_secs(600),
            ),
            PollOutcome::Refreshed(true)
        );
        assert!(service
            .list_cached()
            .expect("list cached")
            .iter()
            .any(|a| a.name == "Gamma"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn watcher_flushes_after_max_settle_cycles_under_continuous_churn() {
        let (base, _db, mock_state, scan_count, service) =
            setup_service("churn", "fp_0", vec![sample_app("a1", "Alpha")]);

        service.refresh_index().expect("initial refresh");
        let mut pending = None;
        let t0 = Instant::now();

        for i in 1..=WATCH_MAX_SETTLE_CYCLES {
            mock_state.lock().unwrap().fingerprint = format!("fp_{i}");
            assert_eq!(
                service.poll_watcher_step(
                    &mut pending,
                    t0 + Duration::from_secs(i as u64),
                    Duration::from_secs(2),
                    Duration::from_secs(600),
                ),
                PollOutcome::Settling(Duration::from_secs(2))
            );
        }

        {
            let mut st = mock_state.lock().unwrap();
            st.fingerprint = "fp_final".to_string();
            st.apps.push(sample_app("a2", "Delta"));
        }
        assert_eq!(
            service.poll_watcher_step(
                &mut pending,
                t0 + Duration::from_secs(10),
                Duration::from_secs(2),
                Duration::from_secs(600),
            ),
            PollOutcome::Refreshed(true)
        );
        assert_eq!(scan_count.load(Ordering::SeqCst), 2);
        assert!(service
            .list_cached()
            .expect("list cached")
            .iter()
            .any(|a| a.name == "Delta"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn scanned_entry_overrides_survive_refresh_and_can_reset() {
        let (base, _db, _mock_state, _scan_count, service) =
            setup_service("overrides", "fp_1", vec![sample_app("a1", "Alpha")]);

        service.refresh_index().expect("initial refresh");

        let edited = service
            .update_app_entry(UpdateAppEntryInput {
                id: "a1".to_string(),
                name: "Alpha Pro".to_string(),
                keywords: Some("ap alpha".to_string()),
                exec_path: "/apps/Alpha".to_string(),
                args: Some("--fast".to_string()),
                working_dir: Some("/work".to_string()),
                hidden: true,
            })
            .expect("update app entry");
        assert_eq!(edited.name, "Alpha Pro");
        assert_eq!(edited.keywords, "ap alpha");
        assert_eq!(edited.args.as_deref(), Some("--fast"));
        assert!(edited.hidden);
        assert!(edited.customized);

        // Unchanged raw scan does not report false-positive change or wipe overrides
        assert!(!service.refresh_index_if_changed().expect("refresh if changed"));
        let after_refresh = service.refresh_index().expect("force refresh");
        assert_eq!(after_refresh.len(), 1);
        assert_eq!(after_refresh[0].name, "Alpha Pro");
        assert!(after_refresh[0].hidden);
        assert!(after_refresh[0].customized);

        // Resetting restores the original scanned fields
        let restored = service
            .reset_app_entry("a1")
            .expect("reset app entry")
            .expect("entry exists");
        assert_eq!(restored.name, "Alpha");
        assert!(!restored.hidden);
        assert!(!restored.customized);

        let _ = std::fs::remove_dir_all(&base);
    }
}
