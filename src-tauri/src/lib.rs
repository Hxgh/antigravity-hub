pub mod adapters;
pub mod agy_runner;
pub mod autostart;
pub mod commands;
pub mod fs_safe;
pub mod http_bridge;
pub mod kit {
    #[rustfmt::skip]
    pub mod shortcuts;
    #[rustfmt::skip]
    pub mod update_verify;
    #[rustfmt::skip]
    pub mod updater;
    #[rustfmt::skip]
    pub mod window;
}
#[cfg(target_os = "macos")]
pub mod macos_window;
pub mod models;
pub mod proxy;
pub mod sandbox;
pub mod services;
pub mod shortcuts;
pub mod store;
mod t3_apply;
pub mod t3_sync;
pub mod tray;
pub mod update;
pub mod web_server;
pub mod window_state;

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use services::AppService;
use shortcuts::ShortcutRuntimeState;
use tauri::{Manager, RunEvent, WindowEvent};
use tauri_plugin_global_shortcut::ShortcutState;
use tray::DesktopRuntimeState;
use window_state::{
    acquire_single_desktop_instance, restore_window_state, spawn_single_instance_focus_loop,
    WindowStateTracker,
};

pub fn run() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--issue-device-key") {
        let name = args.get(pos + 1).filter(|v| !v.starts_with("--")).cloned();
        let service = AppService::new(None);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("init tokio runtime");
        match rt.block_on(service.create_web_device(name)) {
            Ok(created) => {
                println!(
                    "Authorized device created: {} ({})",
                    created.device.device_name, created.device.device_id
                );
                println!("Device Key (shown once): {}", created.device_key);
                return;
            }
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        }
    }
    if args.iter().any(|a| a == "--serve") {
        let host = args
            .windows(2)
            .find(|w| w[0] == "--host")
            .map(|w| w[1].clone());
        let port = args
            .windows(2)
            .find(|w| w[0] == "--port")
            .and_then(|w| w[1].parse::<u16>().ok());
        let allow_lan = args.iter().any(|a| a == "--lan").then_some(true);
        let static_dir = args
            .windows(2)
            .find(|w| w[0] == "--static-dir")
            .map(|w| PathBuf::from(&w[1]))
            .or_else(commands::fallback_static_dir);
        let service = AppService::new(None);
        if let Err(err) =
            http_bridge::run_headless_http_server(service, host, port, allow_lan, static_dir)
        {
            eprintln!("{err}");
            std::process::exit(1);
        }
        return;
    }

    let data_dir = store::default_data_dir();
    let Some(single_instance_listener) = acquire_single_desktop_instance(&data_dir) else {
        return;
    };

    let autostart_boot = autostart::launched_via_autostart();
    autostart::reconcile_if_enabled(&data_dir);

    let initial_close_to_tray = store::load_or_init_settings(&data_dir)
        .map(|s| s.close_to_tray)
        .unwrap_or(true);

    let service = AppService::new(None);
    let setup_service = service.clone();
    let tracker = WindowStateTracker::new(data_dir.clone());
    let event_tracker = tracker.clone();
    let runtime_state =
        DesktopRuntimeState::new(initial_close_to_tray, data_dir.clone(), tracker.clone());
    let mut single_instance_listener = Some(single_instance_listener);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state == ShortcutState::Pressed {
                        let shortcut_runtime = app.state::<ShortcutRuntimeState>();
                        if shortcut_runtime.should_trigger_now() {
                            tray::toggle_main_window(app);
                        }
                    }
                })
                .build(),
        )
        .manage(service)
        .manage(runtime_state)
        .manage(ShortcutRuntimeState::default())
        .manage(update::ManagerState::default())
        .setup(move |app| {
            let _ = tray::setup_tray(app.handle(), initial_close_to_tray);
            update::spawn_startup_cache_cleanup(app.handle().clone());

            let hook_handle = app.handle().clone();
            setup_service.set_settings_updated_hook(Arc::new(move |updated| {
                tray::sync_tray_preference(&hook_handle, updated.close_to_tray);
            }));
            let event_handle = app.handle().clone();
            setup_service.set_hub_event_hook(Arc::new(move |event| {
                use tauri::Emitter;
                let _ = event_handle.emit("hub-event", event);
            }));

            if let Some(listener) = single_instance_listener.take() {
                spawn_single_instance_focus_loop(listener, app.handle().clone());
            }
            if let Some(main_win) = app.get_webview_window("main") {
                #[cfg(target_os = "macos")]
                macos_window::configure_window(&main_win);
                restore_window_state(&main_win, &data_dir);
                if autostart_boot {
                    if initial_close_to_tray {
                        let _ = main_win.close();
                        #[cfg(target_os = "macos")]
                        {
                            let _ = app
                                .handle()
                                .set_activation_policy(tauri::ActivationPolicy::Accessory);
                        }
                    } else {
                        #[cfg(target_os = "macos")]
                        {
                            let _ = app.handle().hide();
                        }
                        let _ = main_win.hide();
                    }
                } else {
                    let _ = main_win.show();
                    let _ = main_win.set_focus();
                }
            }

            let handle = app.handle().clone();
            let resolver: web_server::AssetResolverFn = Arc::new(move |rel: &str| {
                handle
                    .asset_resolver()
                    .get(rel.to_string())
                    .map(|asset| (asset.bytes.to_vec(), asset.mime_type))
            });
            let svc = setup_service.clone();
            let shortcut_app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                svc.set_asset_resolver(resolver).await;
                if let Ok((_, settings, _)) = svc.load_state().await {
                    let _ = shortcuts::apply_toggle_shortcut_from_settings(
                        &shortcut_app,
                        &svc,
                        &settings,
                    )
                    .await;
                    if settings.web_server.auto_start {
                        let _ = http_bridge::start_embedded_web_server(
                            svc,
                            commands::fallback_static_dir(),
                        )
                        .await;
                    }
                }
            });
            Ok(())
        })
        .on_window_event(move |window, event| {
            if window.label() != "main" {
                return;
            }
            if let Some(webview_win) = window.app_handle().get_webview_window("main") {
                match event {
                    WindowEvent::Resized(_) | WindowEvent::Moved(_) => {
                        if matches!(event, WindowEvent::Resized(_)) {
                            #[cfg(target_os = "macos")]
                            macos_window::refresh_window_chrome(&webview_win);
                            if let Ok(size_info) =
                                crate::window_state::read_window_size_info(&webview_win)
                            {
                                use tauri::Emitter;
                                let _ = webview_win.emit("window-size-changed", size_info);
                            }
                        }
                        event_tracker.capture(&webview_win, true);
                    }
                    WindowEvent::Focused(_) => {
                        #[cfg(target_os = "macos")]
                        macos_window::refresh_window_chrome(&webview_win);
                    }
                    WindowEvent::CloseRequested { .. } => {
                        // Persist bounds before the WebView is torn down (releasing WebView RAM).
                        // When close_to_tray is enabled, RunEvent::ExitRequested keeps the light
                        // Rust backend + embedded Web server + system tray alive.
                        event_tracker.capture(&webview_win, true);
                    }
                    _ => {}
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_dashboard,
            commands::update_settings,
            commands::discover_oauth_defaults,
            commands::sync_defaults_from_t3,
            commands::import_from_t3,
            commands::preview_import,
            commands::apply_import,
            commands::read_local_import_file,
            commands::export_pool,
            commands::write_local_export_file,
            commands::resolve_rt_account,
            commands::start_official_login,
            commands::complete_official_login,
            commands::cancel_official_login,
            commands::open_external_url,
            commands::add_manual_account,
            commands::update_account,
            commands::delete_account,
            commands::batch_account_action,
            commands::refresh_single_quota,
            commands::start_quota_refresh,
            commands::get_quota_refresh_status,
            commands::refresh_batch_quota,
            commands::probe_account_manual,
            commands::start_probe_batch,
            commands::get_probe_batch_status,
            commands::sync_account_to_t3,
            commands::preview_t3_apply,
            commands::apply_t3_selection,
            commands::toggle_t3_enabled,
            commands::remove_from_t3,
            commands::set_account_as_cli_default,
            commands::get_web_server_status,
            commands::start_web_server,
            commands::stop_web_server,
            commands::update_web_server_config,
            commands::create_web_device,
            commands::rotate_web_device_key,
            commands::rename_web_device,
            commands::issue_web_pairing,
            commands::revoke_web_device,
            commands::revoke_all_web_devices,
            commands::get_toggle_shortcut_status,
            commands::check_toggle_shortcut,
            commands::resolve_toggle_shortcut,
            commands::set_toggle_shortcut_paused,
            commands::get_app_version,
            commands::open_url,
            commands::update_state,
            commands::check_update,
            commands::download_update,
            commands::pause_update,
            commands::cancel_update,
            commands::install_update,
            commands::get_autostart_status,
            commands::set_autostart_enabled,
            commands::get_window_size_info,
            commands::reset_window_size,
            commands::set_tray_language,
            commands::set_header_style,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|app_handle, event| match event {
        RunEvent::ExitRequested { api, code, .. } => {
            let runtime = app_handle.state::<DesktopRuntimeState>();
            let is_explicit = runtime.explicit_quit.load(Ordering::SeqCst) || code.is_some();
            let keep_in_tray = runtime.close_to_tray.load(Ordering::SeqCst);
            let closed_last_window = app_handle.webview_windows().is_empty();
            if !is_explicit && keep_in_tray && closed_last_window {
                api.prevent_exit();
                #[cfg(target_os = "macos")]
                {
                    let _ = app_handle.set_activation_policy(tauri::ActivationPolicy::Accessory);
                }
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } => {
            tray::open_or_focus_main_window(app_handle);
        }
        _ => {}
    });
}
