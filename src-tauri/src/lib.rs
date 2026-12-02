mod db;
mod engine;
mod dash;
mod hls;
mod server;
mod settings;
mod ytdlp;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(engine::Downloads::default())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            app.manage(db::Db::open(&dir.join("downloads.db"))?);
            app.manage(settings::SettingsState::load(&dir.join("settings.json")));
            engine::restore_downloads(app.handle());
            server::start(app.handle())?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            engine::start_download,
            engine::pause_download,
            engine::resume_download,
            engine::list_downloads,
            engine::delete_download,
            engine::open_download,
            engine::reveal_download,
            server::get_pairing,
            settings::get_settings,
            settings::set_settings,
            settings::choose_folder
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}