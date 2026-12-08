use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};
use tauri::{ipc::Channel, AppHandle, Manager};
use tauri_plugin_updater::UpdaterExt;

const UPDATE_FILE: &str = "pending-update.bin";
const PART_FILE: &str = "pending-update.part";
const INFO_FILE: &str = "pending-update.json";

#[derive(Clone, Serialize)]
#[serde(tag = "event", content = "data")]
pub enum DownloadEvent {
    #[serde(rename_all = "camelCase")]
    Started { content_length: Option<u64> },
    #[serde(rename_all = "camelCase")]
    Progress { chunk_length: usize },
    Finished,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingUpdateInfo {
    pub version: String,
    pub install_on_restart: bool,
}

fn cache_paths(app: &AppHandle) -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok((dir.join(UPDATE_FILE), dir.join(PART_FILE), dir.join(INFO_FILE)))
}

#[tauri::command]
pub async fn download_update(
    app: AppHandle,
    on_event: Channel<DownloadEvent>,
) -> Result<String, String> {
    let update = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "No update is currently available".to_string())?;
    let version = update.version.clone();
    let (update_path, part_path, info_path) = cache_paths(&app)?;
    let dir = update_path
        .parent()
        .ok_or_else(|| "Could not find the update cache folder".to_string())?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&info_path);
    let _ = fs::remove_file(&update_path);
    let _ = fs::remove_file(&part_path);

    let mut started = false;
    let bytes = update
        .download(
            |chunk_length, content_length| {
                if !started {
                    let _ = on_event.send(DownloadEvent::Started { content_length });
                    started = true;
                }
                let _ = on_event.send(DownloadEvent::Progress { chunk_length });
            },
            || {
                let _ = on_event.send(DownloadEvent::Finished);
            },
        )
        .await
        .map_err(|e| e.to_string())?;

    fs::write(&part_path, bytes).map_err(|e| e.to_string())?;
    fs::rename(&part_path, &update_path).map_err(|e| e.to_string())?;
    let info = PendingUpdateInfo {
        version: version.clone(),
        install_on_restart: false,
    };
    let json = serde_json::to_vec_pretty(&info).map_err(|e| e.to_string())?;
    fs::write(&info_path, json).map_err(|e| e.to_string())?;
    Ok(version)
}

#[tauri::command]
pub fn get_pending_update_info(app: AppHandle) -> Result<Option<PendingUpdateInfo>, String> {
    let (update_path, _, info_path) = cache_paths(&app)?;
    if !update_path.exists() || !info_path.exists() {
        return Ok(None);
    }
    let json = fs::read(&info_path).map_err(|e| e.to_string())?;
    let info: PendingUpdateInfo = serde_json::from_slice(&json).map_err(|e| e.to_string())?;
    Ok(Some(info))
}

#[tauri::command]
pub fn defer_update_install(app: AppHandle) -> Result<(), String> {
    let (_, _, info_path) = cache_paths(&app)?;
    let json = fs::read(&info_path).map_err(|e| e.to_string())?;
    let mut info: PendingUpdateInfo = serde_json::from_slice(&json).map_err(|e| e.to_string())?;
    info.install_on_restart = true;
    let json = serde_json::to_vec_pretty(&info).map_err(|e| e.to_string())?;
    fs::write(info_path, json).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn install_pending_update(app: AppHandle) -> Result<(), String> {
    let (update_path, _, info_path) = cache_paths(&app)?;
    let json = fs::read(&info_path).map_err(|e| e.to_string())?;
    let info: PendingUpdateInfo = serde_json::from_slice(&json).map_err(|e| e.to_string())?;
    let bytes = fs::read(&update_path).map_err(|e| e.to_string())?;
    let update = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "The update is no longer available from the update feed".to_string())?;
    if update.version != info.version {
        return Err("A newer update is available. Check for updates and download it first.".into());
    }
    update.install(bytes).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(update_path);
    let _ = fs::remove_file(info_path);
    Ok(())
}
