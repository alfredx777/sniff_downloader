mod db;
mod engine;
mod dash;
mod hls;
mod icons;
mod server;
mod settings;
mod updates;
mod ytdlp;

use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Manager,
};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .manage(engine::Downloads::default())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            app.manage(db::Db::open(&dir.join("downloads.db"))?);
            let settings_state = settings::SettingsState::load(&dir.join("settings.json"));
            #[cfg(all(windows, not(debug_assertions)))]
            let start_with_windows = settings_state.get().start_with_windows;
            app.manage(settings_state);
            #[cfg(all(windows, not(debug_assertions)))]
            if let Err(error) = settings::sync_startup_preference(start_with_windows) {
                eprintln!("could not configure Veloce startup: {error}");
            }

            let open = MenuItem::with_id(app, "open", "Open Veloce", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Exit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;
            let icon = app
                .default_window_icon()
                .ok_or("application icon is missing")?
                .clone();
            TrayIconBuilder::new()
                .icon(icon)
                .menu(&menu)
                .tooltip("Veloce")
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        if let Some(window) = tray.app_handle().get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                })
                .build(app)?;

            engine::restore_downloads(app.handle());
            server::start(app.handle())?;
            let background_launch = std::env::args().any(|arg| arg == "--background");
            if let Some(window) = app.get_webview_window("main") {
                if background_launch {
                    let _ = window.hide();
                } else {
                    let _ = window.show();
                }
            }
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut timer = tokio::time::interval(std::time::Duration::from_secs(15));
                loop {
                    timer.tick().await;
                    engine::schedule(&handle);
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            engine::start_download,
            engine::start_playlist_download,
            engine::pause_download,
            engine::resume_download,
            engine::pause_all,
            engine::resume_all,
            engine::list_downloads,
            engine::delete_download,
            engine::open_download,
            engine::reveal_download,
            server::list_pairing_requests,
            server::decide_pairing_request,
            settings::get_settings,
            settings::set_settings,
            settings::choose_folder,
            icons::get_file_icon,
            ytdlp::list_playlist,
            updates::download_update,
            updates::get_pending_update_info,
            updates::defer_update_install,
            updates::install_pending_update
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
