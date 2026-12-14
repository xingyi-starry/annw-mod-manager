mod commands;
mod error;
mod model;
mod registry;
mod state;
mod update;

pub use state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(
            AppState::initialize()
                .unwrap_or_else(|error| panic!("failed to initialize local state: {error}")),
        )
        .invoke_handler(tauri::generate_handler![
            commands::discover_games,
            commands::select_game_root,
            commands::bootstrap,
            commands::refresh_registry,
            commands::plan_install,
            commands::install_mod,
            commands::plan_uninstall,
            commands::uninstall_mod,
            commands::verify_installation,
            commands::update_settings,
            commands::check_app_updates,
            commands::clear_cache,
        ])
        .run(tauri::generate_context!())
        .expect("error while running ANNW Mod Manager");
}
