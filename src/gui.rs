use crate::config::AppConfig;
use crate::server::start_local_server;
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    window::WindowBuilder,
};
use wry::WebViewBuilder;

pub fn launch_desktop_app(cfg: AppConfig) -> Result<(), String> {
    let (url, _token) = start_local_server(cfg)?;

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("ProjHub — Trung tâm Quản lý Dự án")
        .with_inner_size(LogicalSize::new(1340.0, 840.0))
        .with_min_inner_size(LogicalSize::new(980.0, 620.0))
        .build(&event_loop)
        .map_err(|e| format!("Không khởi tạo được cửa sổ macOS: {e}"))?;

    let _webview = WebViewBuilder::new()
        .with_url(&url)
        .with_devtools(cfg!(debug_assertions))
        .build(&window)
        .map_err(|e| format!("Không khởi tạo được WebView: {e}"))?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            *control_flow = ControlFlow::Exit;
        }
    });
}
