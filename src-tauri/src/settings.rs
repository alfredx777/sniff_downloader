use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, OnceLock, RwLock,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};

/// Global speed limit in bytes per second (0 = unlimited). Every download reads it.
pub static SPEED_LIMIT: AtomicU64 = AtomicU64::new(0);
static NEXT_SLOT: OnceLock<Mutex<Instant>> = OnceLock::new();

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Bumped when startup defaults change so existing profiles can be migrated once.
    pub startup_policy_version: u32,
    pub download_dir: Option<String>,
    pub max_active: u32,
    pub connections: u32,
    pub speed_limit_kbps: u64,
    pub max_height: u32,
    pub start_with_windows: bool,
    /// Unix timestamp in milliseconds; queued downloads wait until this time.
    pub schedule_at: Option<u64>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            startup_policy_version: 1,
            download_dir: None,
            max_active: 3,
            connections: 8,
            speed_limit_kbps: 0,
            max_height: 1080,
            start_with_windows: true,
            schedule_at: None,
        }
    }
}

pub struct SettingsState {
    cfg: RwLock<Settings>,
    path: PathBuf,
}

impl SettingsState {
    pub fn load(path: &Path) -> Self {
        let saved = std::fs::read_to_string(path).ok();
        let mut cfg: Settings = saved
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();

        // Earlier Veloce releases defaulted this off. Turn it on once for existing
        // profiles, then preserve any choice the user makes in Settings afterward.
        let startup_policy_version = saved
            .as_deref()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
            .and_then(|value| value.get("startup_policy_version").and_then(|v| v.as_u64()))
            .unwrap_or(0);
        if startup_policy_version < 1 {
            cfg.start_with_windows = true;
            cfg.startup_policy_version = 1;
            if let Ok(json) = serde_json::to_string_pretty(&cfg) {
                if let Err(error) = std::fs::write(path, json) {
                    eprintln!("could not save startup preference migration: {error}");
                }
            }
        }
        SPEED_LIMIT.store(cfg.speed_limit_kbps.saturating_mul(1024), Ordering::Relaxed);
        Self {
            cfg: RwLock::new(cfg),
            path: path.to_path_buf(),
        }
    }

    pub fn get(&self) -> Settings {
        self.cfg.read().unwrap().clone()
    }
}

/// Apply the saved login-start preference when the installed app launches.
#[cfg(all(windows, not(debug_assertions)))]
pub fn sync_startup_preference(enabled: bool) -> Result<(), String> {
    set_startup(enabled)
}

/// The folder new downloads go to: the one from settings, else the system Downloads folder.
pub fn download_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let cfg = app.state::<SettingsState>().get();
    if let Some(d) = cfg
        .download_dir
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        let p = PathBuf::from(d);
        std::fs::create_dir_all(&p)
            .map_err(|e| format!("can't use the download folder: {e}"))?;
        return Ok(p);
    }
    app.path().download_dir().map_err(|e| e.to_string())
}

/// Called after every chunk: sleeps just long enough to keep ALL downloads together under the limit.
pub async fn throttle(bytes: u64) {
    let limit = SPEED_LIMIT.load(Ordering::Relaxed);
    if limit == 0 || bytes == 0 {
        return;
    }
    let start = {
        let slot = NEXT_SLOT.get_or_init(|| Mutex::new(Instant::now()));
        let mut next = slot.lock().unwrap();
        let now = Instant::now();
        let start = if *next > now { *next } else { now };
        *next = start + Duration::from_secs_f64(bytes as f64 / limit as f64);
        start
    };
    tokio::time::sleep_until(tokio::time::Instant::from_std(start)).await;
}

#[tauri::command]
pub fn get_settings(state: tauri::State<'_, SettingsState>) -> Settings {
    state.get()
}

#[tauri::command]
pub fn set_settings(
    app: AppHandle,
    state: tauri::State<'_, SettingsState>,
    settings: Settings,
) -> Result<(), String> {
    let old = state.get();
    let mut s = settings;
    s.max_active = s.max_active.clamp(1, 8);
    s.connections = s.connections.clamp(1, 16);
    s.speed_limit_kbps = s.speed_limit_kbps.min(10_000_000);
    if ![360, 480, 720, 1080, 1440, 2160].contains(&s.max_height) {
        s.max_height = 1080;
    }
    s.download_dir = s
        .download_dir
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty());
    if let Some(d) = &s.download_dir {
        std::fs::create_dir_all(d).map_err(|e| format!("can't use that folder: {e}"))?;
    }

    if old.start_with_windows != s.start_with_windows {
        set_startup(s.start_with_windows)?;
    }

    let json = serde_json::to_string_pretty(&s).map_err(|e| e.to_string())?;
    std::fs::write(&state.path, json).map_err(|e| e.to_string())?;

    SPEED_LIMIT.store(s.speed_limit_kbps.saturating_mul(1024), Ordering::Relaxed);
    *state.cfg.write().unwrap() = s;
    crate::engine::schedule(&app); // a higher limit may let queued items start now
    Ok(())
}

fn set_startup(enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::process::Command;
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let value = format!("\"{}\" --background", exe.display());
            // Remove the old value from before the Veloce rebrand.
            let _ = Command::new("reg.exe")
                .args(["delete", key, "/v", "MyIDM", "/f"])
                .output();
            let output = Command::new("reg.exe")
                .args(["add", key, "/v", "Veloce", "/t", "REG_SZ", "/d", &value, "/f"])
                .output()
                .map_err(|e| format!("could not configure Windows startup: {e}"))?;
            if !output.status.success() {
                return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
            }
        } else {
            let _ = Command::new("reg.exe")
                .args(["delete", key, "/v", "Veloce", "/f"])
                .output();
            let _ = Command::new("reg.exe")
                .args(["delete", key, "/v", "MyIDM", "/f"])
                .output();
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        if enabled {
            Err("start with Windows is only available on Windows".to_string())
        } else {
            Ok(())
        }
    }
}

#[tauri::command]
pub async fn choose_folder(app: AppHandle) -> Option<String> {
    pick_folder_for_app(&app).await
}

pub async fn pick_folder_for_app(app: &AppHandle) -> Option<String> {
    let window = app.get_webview_window("main");
    let was_visible = window
        .as_ref()
        .and_then(|window| window.is_visible().ok())
        .unwrap_or(false);

    if let Some(window) = &window {
        let _ = window.show();
        let _ = window.set_focus();
    }

    let selected = match window.as_ref() {
        Some(parent) => rfd::AsyncFileDialog::new()
            .set_parent(parent)
            .pick_folder()
            .await,
        None => rfd::AsyncFileDialog::new().pick_folder().await,
    }
    .map(|handle| handle.path().to_string_lossy().into_owned());

    if !was_visible {
        if let Some(window) = window {
            let _ = window.hide();
        }
    }
    selected
}
