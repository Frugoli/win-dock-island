#![cfg(windows)]

use crate::model::{SettingsEvent, SettingsPanel, SettingsTab};
use crate::theme::{Win11Palette, install_win11_fonts};
use crossbeam_channel::Sender;
use dock_core::DockConfig;
use std::sync::Arc;
use std::time::{Duration, Instant};
use thiserror::Error;
use windows::core::BOOL;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::{EventLoopBuilderExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

#[derive(Debug, Error)]
pub enum SettingsWindowError {
    #[error("failed to create settings event loop: {0}")]
    EventLoop(String),
    #[error("failed to create settings window: {0}")]
    Window(String),
    #[error("wgpu initialization failed: {0}")]
    Gpu(String),
}

/// Commands sent from the Dock to the settings host thread.
#[derive(Debug, Clone)]
pub enum SettingsCommand {
    /// Opens the window (or focuses it if already open) showing `config`.
    Open { config: DockConfig, system_is_dark: bool },
    /// The Dock changed its config (context menu toggles); refresh an open window.
    Sync { config: DockConfig, system_is_dark: bool },
    /// Switches the active tab in an open settings window.
    SelectTab(SettingsTab),
    /// Closes the window (releasing its GPU memory) but keeps the event loop alive, so the
    /// host can be reused by a Dock that is started again in the same process.
    Close,
    Shutdown,
}

struct GpuSettingsState {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    egui_ctx: egui::Context,
    egui_winit: egui_winit::State,
    egui_renderer: egui_wgpu::Renderer,
    last_chrome_dark: Option<bool>,
}

struct SettingsApp {
    panel: SettingsPanel,
    gpu: Option<GpuSettingsState>,
    /// Pending "open" request to fulfil once the event loop can create windows.
    want_open: bool,
    next_repaint: Option<Instant>,
}

fn window_hwnd(window: &Window) -> Option<HWND> {
    let handle = window.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut std::ffi::c_void)),
        _ => None,
    }
}

/// Converts an `egui::Color32` to a Win32 `COLORREF` (`0x00BBGGRR`).
fn color32_to_colorref(c: egui::Color32) -> u32 {
    (c.r() as u32) | ((c.g() as u32) << 8) | ((c.b() as u32) << 16)
}

/// Applies Windows 11 native title bar styling (immersive dark/light mode, rounded corners,
/// and caption color synced with the Win11 Settings backdrop).
fn apply_win11_window_chrome(window: &Window, dark: bool) {
    let Some(hwnd) = window_hwnd(window) else {
        return;
    };
    let palette = Win11Palette::for_mode(dark);
    let dark_flag = BOOL::from(dark);
    let corner_pref = DWMWCP_ROUND;
    let caption_color = color32_to_colorref(palette.backdrop);
    let text_color = color32_to_colorref(palette.text_primary);

    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_flag as *const BOOL).cast(),
            std::mem::size_of::<BOOL>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            std::ptr::from_ref(&corner_pref).cast(),
            std::mem::size_of_val(&corner_pref) as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&caption_color as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&text_color as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

fn backdrop_clear_color(dark: bool, is_srgb: bool) -> wgpu::Color {
    let c = Win11Palette::for_mode(dark).backdrop;
    let to_channel = |v: u8| {
        let s = (v as f64) / 255.0;
        if is_srgb {
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        } else {
            s
        }
    };
    wgpu::Color {
        r: to_channel(c.r()),
        g: to_channel(c.g()),
        b: to_channel(c.b()),
        a: 1.0,
    }
}

impl SettingsApp {
    fn open_window(&mut self, event_loop: &ActiveEventLoop) {
        let dark = self.panel.effective_dark();
        if let Some(gpu) = &mut self.gpu {
            if gpu.last_chrome_dark != Some(dark) {
                apply_win11_window_chrome(&gpu.window, dark);
                gpu.last_chrome_dark = Some(dark);
            }
            gpu.window.set_minimized(false);
            gpu.window.focus_window();
            gpu.window.request_redraw();
            return;
        }
        match create_gpu_state(event_loop, dark) {
            Ok(gpu) => {
                gpu.window.request_redraw();
                self.gpu = Some(gpu);
            }
            Err(err) => tracing::error!("dock-settings: {err}"),
        }
    }

    /// Destroys the window and every GPU resource; the host thread stays idle for reopening.
    fn close_window(&mut self) {
        if self.gpu.take().is_some() {
            tracing::info!("dock-settings window closed and GPU memory released");
        }
        self.panel.close_requested = false;
        self.next_repaint = None;
    }
}

fn create_gpu_state(
    event_loop: &ActiveEventLoop,
    initial_dark: bool,
) -> Result<GpuSettingsState, SettingsWindowError> {
    let attrs = Window::default_attributes()
        .with_title("Ajustes do Dock — Win Dock Island")
        .with_inner_size(LogicalSize::new(880.0, 620.0))
        .with_min_inner_size(LogicalSize::new(700.0, 500.0))
        // Own class name: winit and tao (Tauri, same process) both default to "Window Class".
        .with_class_name("DockWin11SettingsWindow");
    let window = Arc::new(
        event_loop
            .create_window(attrs)
            .map_err(|e| SettingsWindowError::Window(e.to_string()))?,
    );
    apply_win11_window_chrome(&window, initial_dark);
    let size = window.inner_size();

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        ..Default::default()
    });
    let surface = instance
        .create_surface(window.clone())
        .map_err(|e| SettingsWindowError::Gpu(e.to_string()))?;
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: Some(&surface),
        force_fallback_adapter: false,
    }))
    .ok_or_else(|| SettingsWindowError::Gpu("no compatible adapter".into()))?;
    let limits = wgpu::Limits::default().using_resolution(adapter.limits());
    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("dock-settings-device"),
            required_features: wgpu::Features::empty(),
            required_limits: limits,
            memory_hints: wgpu::MemoryHints::MemoryUsage,
        },
        None,
    ))
    .map_err(|e| SettingsWindowError::Gpu(e.to_string()))?;

    let caps = surface.get_capabilities(&adapter);
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| !f.is_srgb())
        .unwrap_or(caps.formats[0]);
    let surface_config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        width: size.width.max(1),
        height: size.height.max(1),
        present_mode: wgpu::PresentMode::Fifo,
        alpha_mode: caps.alpha_modes[0],
        view_formats: vec![],
        desired_maximum_frame_latency: 2,
    };
    surface.configure(&device, &surface_config);

    let egui_ctx = egui::Context::default();
    install_win11_fonts(&egui_ctx);
    let egui_winit = egui_winit::State::new(
        egui_ctx.clone(),
        egui::ViewportId::ROOT,
        &window,
        Some(window.scale_factor() as f32),
        None,
        None,
    );
    let egui_renderer = egui_wgpu::Renderer::new(&device, format, None, 1, false);
    Ok(GpuSettingsState {
        window,
        surface,
        surface_config,
        device,
        queue,
        egui_ctx,
        egui_winit,
        egui_renderer,
        last_chrome_dark: Some(initial_dark),
    })
}

impl ApplicationHandler<SettingsCommand> for SettingsApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.want_open {
            self.want_open = false;
            self.open_window(event_loop);
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, command: SettingsCommand) {
        match command {
            SettingsCommand::Open {
                config,
                system_is_dark,
            } => {
                self.panel.sync_external(config, system_is_dark);
                self.panel.status_banner = None;
                self.open_window(event_loop);
            }
            SettingsCommand::Sync {
                config,
                system_is_dark,
            } => {
                self.panel.sync_external(config, system_is_dark);
                let dark = self.panel.effective_dark();
                if let Some(gpu) = &mut self.gpu {
                    if gpu.last_chrome_dark != Some(dark) {
                        apply_win11_window_chrome(&gpu.window, dark);
                        gpu.last_chrome_dark = Some(dark);
                    }
                    gpu.window.request_redraw();
                }
            }
            SettingsCommand::SelectTab(tab) => {
                self.panel.active_tab = tab;
                if let Some(gpu) = &self.gpu {
                    gpu.window.request_redraw();
                }
            }
            SettingsCommand::Close => self.close_window(),
            SettingsCommand::Shutdown => {
                self.close_window();
                event_loop.exit();
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        match (self.next_repaint, &self.gpu) {
            (Some(at), Some(gpu)) if at <= Instant::now() => {
                self.next_repaint = None;
                gpu.window.request_redraw();
                event_loop.set_control_flow(ControlFlow::Wait);
            }
            (Some(at), Some(_)) => event_loop.set_control_flow(ControlFlow::WaitUntil(at)),
            _ => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };

        let response = gpu.egui_winit.on_window_event(&gpu.window, &event);
        if response.repaint {
            gpu.window.request_redraw();
        }

        match event {
            WindowEvent::CloseRequested => {
                self.panel.request_close();
                self.close_window();
            }
            WindowEvent::Resized(new_size) => {
                if new_size.width > 0 && new_size.height > 0 {
                    gpu.surface_config.width = new_size.width;
                    gpu.surface_config.height = new_size.height;
                    gpu.surface.configure(&gpu.device, &gpu.surface_config);
                    gpu.window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                let raw_input = gpu.egui_winit.take_egui_input(&gpu.window);
                let full_output = gpu.egui_ctx.run(raw_input, |ctx| {
                    self.panel.draw_ui(ctx);
                });

                // Keep the native Win11 title bar synced whenever the user switches Light/Dark/Auto.
                let dark = self.panel.effective_dark();
                if gpu.last_chrome_dark != Some(dark) {
                    apply_win11_window_chrome(&gpu.window, dark);
                    gpu.last_chrome_dark = Some(dark);
                }

                let repaint_delay = full_output
                    .viewport_output
                    .get(&egui::ViewportId::ROOT)
                    .map(|v| v.repaint_delay)
                    .unwrap_or(Duration::MAX);
                gpu.egui_winit
                    .handle_platform_output(&gpu.window, full_output.platform_output);

                let tris = gpu
                    .egui_ctx
                    .tessellate(full_output.shapes, full_output.pixels_per_point);
                for (id, image_delta) in &full_output.textures_delta.set {
                    gpu.egui_renderer
                        .update_texture(&gpu.device, &gpu.queue, *id, image_delta);
                }

                let screen_desc = egui_wgpu::ScreenDescriptor {
                    size_in_pixels: [gpu.surface_config.width, gpu.surface_config.height],
                    pixels_per_point: full_output.pixels_per_point,
                };

                let frame = match gpu.surface.get_current_texture() {
                    Ok(frame) => frame,
                    Err(_) => {
                        gpu.surface.configure(&gpu.device, &gpu.surface_config);
                        gpu.window.request_redraw();
                        return;
                    }
                };
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let mut encoder =
                    gpu.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("settings-encoder"),
                        });
                gpu.egui_renderer.update_buffers(
                    &gpu.device,
                    &gpu.queue,
                    &mut encoder,
                    &tris,
                    &screen_desc,
                );
                let clear = backdrop_clear_color(dark, gpu.surface_config.format.is_srgb());
                {
                    let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("settings-pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(clear),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        occlusion_query_set: None,
                        timestamp_writes: None,
                    });
                    let mut pass = pass.forget_lifetime();
                    gpu.egui_renderer.render(&mut pass, &tris, &screen_desc);
                }
                gpu.queue.submit(std::iter::once(encoder.finish()));
                frame.present();

                for id in &full_output.textures_delta.free {
                    gpu.egui_renderer.free_texture(id);
                }

                if self.panel.close_requested {
                    self.close_window();
                    return;
                }
                // Repaint only when egui asks for it (animations, hover); otherwise sleep.
                if repaint_delay.is_zero() {
                    gpu.window.request_redraw();
                } else if repaint_delay < Duration::from_secs(3600) {
                    self.next_repaint = Some(Instant::now() + repaint_delay);
                }
            }
            _ => {}
        }
    }
}

/// Handle to the long-lived settings UI thread.
///
/// winit allows only one event loop per process, so instead of creating a new loop for every
/// "Ajustes do Dock…" click (which fails from the second time on) a single host thread keeps
/// an idle loop (no window, no GPU memory) and creates/destroys the window on demand.
pub struct SettingsHost {
    proxy: EventLoopProxy<SettingsCommand>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl SettingsHost {
    pub fn spawn(
        initial: DockConfig,
        system_is_dark: bool,
        tx: Sender<SettingsEvent>,
    ) -> Result<Self, SettingsWindowError> {
        let (proxy_tx, proxy_rx) = crossbeam_channel::bounded(1);
        let thread = std::thread::Builder::new()
            .name("dock-settings".into())
            .spawn(move || {
                let event_loop = match EventLoop::<SettingsCommand>::with_user_event()
                    .with_any_thread(true)
                    .build()
                {
                    Ok(el) => el,
                    Err(e) => {
                        let _ = proxy_tx.send(Err(SettingsWindowError::EventLoop(e.to_string())));
                        return;
                    }
                };
                let _ = proxy_tx.send(Ok(event_loop.create_proxy()));
                let mut app = SettingsApp {
                    panel: SettingsPanel::new(initial, system_is_dark, tx),
                    gpu: None,
                    want_open: true,
                    next_repaint: None,
                };
                if let Err(e) = event_loop.run_app(&mut app) {
                    tracing::error!("dock-settings event loop ended: {e}");
                }
            })
            .map_err(|e| SettingsWindowError::EventLoop(e.to_string()))?;
        let proxy = proxy_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|e| SettingsWindowError::EventLoop(e.to_string()))??;
        Ok(Self {
            proxy,
            thread: Some(thread),
        })
    }

    /// Returns `false` when the host thread is gone (the caller should spawn a new host).
    pub fn send(&self, command: SettingsCommand) -> bool {
        self.proxy.send_event(command).is_ok()
    }
}

impl Drop for SettingsHost {
    fn drop(&mut self) {
        // Ask the UI thread to close its window; never block the Dock's exit on it.
        let _ = self.proxy.send_event(SettingsCommand::Shutdown);
        drop(self.thread.take());
    }
}
