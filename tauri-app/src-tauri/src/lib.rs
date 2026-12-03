mod commands;
mod mcp;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(mcp::McpState::new())
        .invoke_handler(tauri::generate_handler![
            commands::search,
            commands::search_batch,
            commands::save_text_file,
            commands::get_config,
            commands::save_config,
            commands::clear_config,
            commands::list_accounts,
            commands::add_account,
            commands::update_account,
            commands::delete_account,
            commands::set_active_account,
            commands::set_default_account,
            commands::clear_default_account,
            commands::refresh_account_status,
            commands::get_mode,
            commands::set_mode_routing,
            commands::set_mode_split,
            commands::get_routing,
            commands::set_routing,
            commands::set_cooldown,
            commands::clear_cooldown,
            commands::get_quota,
            commands::get_proxy,
            commands::set_proxy,
            commands::get_profile,
            commands::set_profile,
            commands::set_account_profile,
            commands::probe_fingerprint,
            commands::verify_signature,
            mcp::mcp_status,
            mcp::mcp_start,
            mcp::mcp_stop,
        ])
        .run(tauri::generate_context!())
        .expect("failed to run FofaEyes");
}
