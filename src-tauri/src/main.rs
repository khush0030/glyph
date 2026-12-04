// Glyph — Tauri v2 core. M0: boot the window, open the SQLite DB and apply the
// §11 schema, expose settings + health commands. Hide the console window on
// Windows release builds (no-op on macOS).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod calendar;
mod commands;
mod credentials;
mod detect;
mod events;
mod gmail;
mod keychain;
mod logging;
mod meet;
mod local;
mod notes;
mod prompt;
mod stt;
mod store;
mod transcript;
mod tray;
mod voices;
mod whisper;
mod window;

use std::sync::Mutex;

use tauri::Manager;

use commands::Db;

fn main() {
    logging::init();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_shell::init())
        .manage(audio::AudioState::default())
        .manage(prompt::PromptState::default())
        .manage(detect::DetectState::default())
        .manage(tray::TrayState::default())
        .setup(|app| {
            // Per-app data dir, e.g. ~/Library/Application Support/ai.oltaflock.glyph
            let dir = app.path().app_data_dir()?;
            let db_path = dir.join("glyph.db");
            let conn = store::open(&db_path)
                .map_err(|e| format!("db init failed: {e}"))?;
            tracing::info!("glyph db ready at {}", db_path.display());
            app.manage(Db(Mutex::new(conn)));
            detect::start_if_enabled(app.handle());
            meet::start();
            window::present_main(app.handle());
            // Menu-bar item. A failure here must not stop the app launching.
            if let Err(e) = tray::init(app.handle()) {
                tracing::error!("tray init failed: {e}");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::health_check,
            commands::open_privacy_settings,
            commands::check_permissions,
            commands::request_permissions,
            commands::request_accessibility,
            commands::open_permission_settings,
            commands::get_settings,
            commands::set_settings,
            credentials::set_credential,
            credentials::delete_credential,
            credentials::credential_status,
            audio::start_recording,
            audio::stop_recording,
            audio::recording_active,
            whisper::transcribe_recording,
            notes::generate_notes,
            local::local_status,
            local::engine_readiness,
            local::get_engine,
            local::set_engine,
            local::download_whisper_model,
            local::pull_llm_model,
            local::start_ollama,
            local::open_ollama_download,
            calendar::calendar_connected,
            calendar::calendar_connect,
            calendar::calendar_disconnect,
            calendar::calendar_upcoming,
            calendar::calendar_attendees,
            calendar::calendar_accounts,
            logging::log_client_error,
            calendar::calendar_sources,
            calendar::calendar_cancel_connect,
            calendar::calendar_apple_access,
            calendar::calendar_apple_enable,
            calendar::calendar_open_privacy,
            calendar::calendar_add_ics,
            calendar::calendar_update_ics,
            calendar::calendar_remove_source,
            calendar::calendar_open_url,
            prompt::show_prompt,
            prompt::prompt_current,
            prompt::prompt_dismiss,
            prompt::prompt_timeout,
            prompt::prompt_record,
            detect::detect_set_enabled,
            tray::tray_update,
            gmail::gmail_send,
            store::notes_cmds::create_note,
            store::notes_cmds::list_notes,
            store::notes_cmds::get_note,
            store::notes_cmds::update_title,
            store::notes_cmds::save_scratch,
            store::notes_cmds::save_segments,
            store::notes_cmds::save_generated,
            store::notes_cmds::set_speaker_name,
            voices::list_voices,
            voices::delete_voice,
            store::notes_cmds::add_action_item,
            store::notes_cmds::delete_action_item,
            store::notes_cmds::set_recording_result,
            store::notes_cmds::delete_note,
            store::notes_cmds::restore_note,
            store::notes_cmds::list_deleted_notes,
            store::notes_cmds::delete_audio,
            store::notes_cmds::reveal_note_files,
            store::notes_cmds::save_note_pdf,
        ])
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(e) => {
            // Logged (file + stderr) instead of a bare panic, then exit non-zero.
            tracing::error!("error while building Glyph: {e}");
            std::process::exit(1);
        }
    };
    app.run(|app, event| match event {
            // Closing the main window (red button / ⌘W) never quits: Glyph
            // keeps running in the menu bar so calendar prompts, join
            // detection and an in-progress recording survive. Quit from the
            // menu-bar item or ⌘Q (`app.exit` still runs RunEvent::Exit).
            tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::CloseRequested { api, .. },
                ..
            } if label == "main" => window::on_main_close(app, &api),
            tauri::RunEvent::Exit => {
                tracing::info!("Glyph exiting");
                audio::shutdown(app);
                detect::shutdown(app);
            }
            // Dock icon clicked (window hidden or minimized): bring it back.
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => window::present_main(app),
            _ => {}
        });
}
