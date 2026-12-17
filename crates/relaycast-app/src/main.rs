#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use relaycast_core::code::{random_hex_id, DEFAULT_DIRECT_PORT};
use relaycast_core::input::{enable_dpi_awareness, is_administrator};
use relaycast_core::server::{start_servers, AppState};
use std::path::PathBuf;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::{Theme, WebContext, WebViewBuilder};

#[cfg(target_os = "windows")]
use tao::platform::windows::WindowExtWindows;
#[cfg(target_os = "windows")]
use wry::{WebViewBuilderExtWindows, WebViewExtWindows};

#[cfg(target_os = "windows")]
fn apply_dark_titlebar(hwnd_raw: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
    let dark: i32 = 1;
    unsafe {
        let _ = DwmSetWindowAttribute(
            HWND(hwnd_raw as _),
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
}

#[cfg(target_os = "windows")]
fn configure_webview2_permissions(webview: &wry::WebView) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_27, COREWEBVIEW2_PERMISSION_KIND,
        COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY, COREWEBVIEW2_PERMISSION_KIND_CAMERA,
        COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ, COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS,
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE, COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS,
        COREWEBVIEW2_PERMISSION_KIND_WINDOW_MANAGEMENT, COREWEBVIEW2_PERMISSION_STATE_ALLOW,
    };
    use webview2_com::{PermissionRequestedEventHandler, ScreenCaptureStartingEventHandler};
    use windows::core::Interface;
    use windows::Win32::System::WinRT::EventRegistrationToken;

    let Ok(core) = (unsafe { webview.controller().CoreWebView2() }) else {
        return;
    };
    unsafe {
        if !cfg!(debug_assertions) {
            if let Ok(settings) = core.Settings() {
                let _ = settings.SetAreDefaultContextMenusEnabled(false);
            }
        }

        let mut perm_token = EventRegistrationToken::default();
        let _ = core.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                args.PermissionKind(&mut kind)?;
                if kind == COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ
                    || kind == COREWEBVIEW2_PERMISSION_KIND_MICROPHONE
                    || kind == COREWEBVIEW2_PERMISSION_KIND_CAMERA
                    || kind == COREWEBVIEW2_PERMISSION_KIND_WINDOW_MANAGEMENT
                    || kind == COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS
                    || kind == COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS
                    || kind == COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY
                {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW)?;
                }
                Ok(())
            })),
            &mut perm_token,
        );

        if let Ok(core27) = core.cast::<ICoreWebView2_27>() {
            let mut cap_token = EventRegistrationToken::default();
            let _ = core27.add_ScreenCaptureStarting(
                &ScreenCaptureStartingEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        let _ = args.SetCancel(false);
                        let _ = args.SetHandled(false);
                    }
                    Ok(())
                })),
                &mut cap_token,
            );
        }
    }
}

fn webview_data_dir(is_admin: bool) -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let folder = if is_admin {
        "WebView2-Admin"
    } else {
        "WebView2"
    };
    let path = base.join("RelayCast").join(folder);
    let _ = std::fs::create_dir_all(&path);
    path
}

fn open_external_url(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("cmd")
            .args(["/c", "start", "", url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

fn main() {
    enable_dpi_awareness();
    let is_admin = is_administrator();
    let local_secret = random_hex_id(24);

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Failed to start Tokio runtime");

    let state = AppState::new(local_secret.clone(), is_admin, DEFAULT_DIRECT_PORT);
    let (local_port, _direct_port) = rt
        .block_on(start_servers(state.clone()))
        .expect("Failed to bind RelayCast local servers");

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("RelayCast")
        .with_inner_size(LogicalSize::new(1360.0, 860.0))
        .with_min_inner_size(LogicalSize::new(980.0, 620.0))
        .build(&event_loop)
        .expect("Failed to create window");

    #[cfg(target_os = "windows")]
    apply_dark_titlebar(window.hwnd());

    let mut web_context = WebContext::new(Some(webview_data_dir(is_admin)));
    let app_url = format!("http://127.0.0.1:{local_port}/?localToken={local_secret}");

    let builder = WebViewBuilder::with_web_context(&mut web_context)
        .with_url(&app_url)
        .with_clipboard(true)
        .with_autoplay(true)
        .with_background_color((9, 12, 18, 255))
        .with_devtools(cfg!(debug_assertions))
        .with_new_window_req_handler(move |uri| {
            if !uri.starts_with(&format!("http://127.0.0.1:{local_port}")) {
                open_external_url(&uri);
            }
            false
        });

    #[cfg(target_os = "windows")]
    let builder = builder
        .with_theme(Theme::Dark)
        .with_browser_accelerator_keys(false);

    let webview = builder
        .build(&window)
        .expect("Failed to initialize WebView2");

    #[cfg(target_os = "windows")]
    configure_webview2_permissions(&webview);

    let shutdown_state = state.clone();
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            rt.block_on(shutdown_state.shutdown());
            *control_flow = ControlFlow::Exit;
        }
    });
}
