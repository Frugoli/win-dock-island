#![cfg(windows)]

use crate::atlas::TextureAtlas;
use crate::scene::{
    aligned_bytes_per_row, compute_dirty_rect, copy_padded_bgra_subrect, frame_unchanged,
    DirtyRect, DockScene, FrameSignature, GlassPillUniform, ScreenUniform, SpriteInstance,
};
use crate::shaders::{GLASS_PILL_WGSL, SPRITE_WGSL};
use bytemuck::cast_slice;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use thiserror::Error;
use windows::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
    HDC, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    UpdateLayeredWindow, UpdateLayeredWindowIndirect, ULW_ALPHA, UPDATELAYEREDWINDOWINFO,
};

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("wgpu adapter unavailable")]
    NoAdapter,
    #[error("wgpu device error: {0}")]
    Device(String),
    #[error("GDI layered surface error: {0}")]
    LayeredSurface(String),
}

struct LayeredBackbuffer {
    width: u32,
    height: u32,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
}

impl LayeredBackbuffer {
    fn new(width: u32, height: u32) -> Result<Self, RenderError> {
        let width = width.max(1);
        let height = height.max(1);
        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            if mem_dc.is_invalid() {
                return Err(RenderError::LayeredSurface("CreateCompatibleDC failed".into()));
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32), // Top-down BGRA DIB matching wgpu texture coordinates
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                Some(mem_dc),
                &bmi,
                DIB_RGB_COLORS,
                &mut bits_ptr,
                None,
                0,
            )
            .map_err(|e| {
                let _ = DeleteDC(mem_dc);
                RenderError::LayeredSurface(format!("CreateDIBSection failed: {e}"))
            })?;
            if bits_ptr.is_null() {
                let _ = DeleteObject(bitmap.into());
                let _ = DeleteDC(mem_dc);
                return Err(RenderError::LayeredSurface("DIB bits pointer was null".into()));
            }
            let old_obj = SelectObject(mem_dc, bitmap.into());
            Ok(Self {
                width,
                height,
                mem_dc,
                bitmap,
                old_obj,
                bits: bits_ptr as *mut u8,
            })
        }
    }

    fn as_mut_slice(&mut self) -> &mut [u8] {
        let len = (self.width as usize) * (self.height as usize) * 4;
        unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
    }

    fn present_to_hwnd(&self, hwnd: HWND, dirty: Option<DirtyRect>) -> Result<(), RenderError> {
        let pt_dst = POINT { x: 0, y: 0 };
        let pt_src = POINT { x: 0, y: 0 };
        let size = SIZE {
            cx: self.width as i32,
            cy: self.height as i32,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        if let Some(d) = dirty {
            let dirty_rc = RECT {
                left: d.x as i32,
                top: d.y as i32,
                right: (d.x.saturating_add(d.width)).min(self.width) as i32,
                bottom: (d.y.saturating_add(d.height)).min(self.height) as i32,
            };
            let info = UPDATELAYEREDWINDOWINFO {
                cbSize: std::mem::size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                hdcDst: HDC::default(),
                pptDst: &pt_dst,
                psize: &size,
                hdcSrc: self.mem_dc,
                pptSrc: &pt_src,
                crKey: windows::Win32::Foundation::COLORREF(0),
                pblend: &blend,
                dwFlags: ULW_ALPHA,
                prcDirty: &dirty_rc,
            };
            if unsafe { UpdateLayeredWindowIndirect(hwnd, &info) }.as_bool() {
                return Ok(());
            }
        }
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&pt_dst),
                Some(&size),
                Some(self.mem_dc),
                Some(&pt_src),
                windows::Win32::Foundation::COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|e| RenderError::LayeredSurface(format!("UpdateLayeredWindow failed: {e}")))
        }
    }
}

impl Drop for LayeredBackbuffer {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.mem_dc, self.old_obj);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

struct ThumbnailEntry {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    width: u32,
    height: u32,
    last_used: Instant,
}

/// Dedicated per-window GPU texture cache, kept separate from the icon/text `TextureAtlas`
/// so large transient window captures never exhaust atlas space.
pub struct WindowThumbnailCache {
    entries: HashMap<u64, ThumbnailEntry>,
}

impl WindowThumbnailCache {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tex_bgl: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        hwnd: u64,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) {
        if width == 0 || height == 0 || rgba.len() != (width as usize) * (height as usize) * 4 {
            return;
        }
        let needs_recreate = self
            .entries
            .get(&hwnd)
            .is_none_or(|e| e.width != width || e.height != height);
        if needs_recreate {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("dock-window-thumbnail"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("dock-window-thumb-bg"),
                layout: tex_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            });
            self.entries.insert(
                hwnd,
                ThumbnailEntry {
                    texture,
                    bind_group,
                    width,
                    height,
                    last_used: Instant::now(),
                },
            );
        }

        if let Some(entry) = self.entries.get_mut(&hwnd) {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &entry.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            entry.last_used = Instant::now();
        }
    }

    pub fn touch(&mut self, hwnd: u64) -> bool {
        if let Some(entry) = self.entries.get_mut(&hwnd) {
            entry.last_used = Instant::now();
            true
        } else {
            false
        }
    }

    pub fn bind_group(&self, hwnd: u64) -> Option<&wgpu::BindGroup> {
        self.entries.get(&hwnd).map(|e| &e.bind_group)
    }

    /// Removes entries for windows that no longer exist or haven't been used for `max_idle`.
    /// Returns the list of evicted `hwnd` keys.
    pub fn prune(&mut self, live_hwnds: &HashSet<u64>, max_idle: Duration) -> Vec<u64> {
        let now = Instant::now();
        let mut evicted = Vec::new();
        self.entries.retain(|&hwnd, entry| {
            let keep = live_hwnds.contains(&hwnd) && now.duration_since(entry.last_used) <= max_idle;
            if !keep {
                evicted.push(hwnd);
            }
            keep
        });
        evicted
    }
}

impl Default for WindowThumbnailCache {
    fn default() -> Self {
        Self::new()
    }
}

/// Hardware-accelerated `wgpu` (DX12) renderer presenting true per-pixel premultiplied alpha
/// directly to a Win32 `WS_EX_LAYERED` overlay via `UpdateLayeredWindow`.
pub struct GpuDockRenderer {
    hwnd: HWND,
    width: u32,
    height: u32,
    device: wgpu::Device,
    queue: wgpu::Queue,
    target_texture: wgpu::Texture,
    target_view: wgpu::TextureView,
    readback_buf: wgpu::Buffer,
    layered: LayeredBackbuffer,
    glass_pipeline: wgpu::RenderPipeline,
    glass_uniform_buf: wgpu::Buffer,
    glass_bind_group: wgpu::BindGroup,
    sprite_pipeline: wgpu::RenderPipeline,
    screen_uniform_buf: wgpu::Buffer,
    screen_bind_group: wgpu::BindGroup,
    tex_bgl: wgpu::BindGroupLayout,
    atlas_sampler: wgpu::Sampler,
    atlas_texture: wgpu::Texture,
    atlas_bind_group: wgpu::BindGroup,
    sprite_instance_buf: wgpu::Buffer,
    sprite_instance_cap: usize,
    thumb_instance_buf: wgpu::Buffer,
    thumb_instance_cap: usize,
    thumbnail_cache: WindowThumbnailCache,
    last_presented: Option<FrameSignature>,
    has_presented_full: bool,
    thumbs_dirty: bool,
}

fn create_offscreen_targets(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Buffer) {
    let format = wgpu::TextureFormat::Bgra8Unorm;
    let target_texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("dock-offscreen-bgra"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target_texture.create_view(&wgpu::TextureViewDescriptor::default());
    let padded_bytes_per_row = aligned_bytes_per_row(width);
    let readback_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("dock-readback-buf"),
        size: (padded_bytes_per_row as u64) * (height as u64),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    (target_texture, target_view, readback_buf)
}

fn request_adapter_for_backend(backends: wgpu::Backends) -> Option<wgpu::Adapter> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends,
        ..Default::default()
    });
    // Hardware adapter first, then software fallback (WARP on DX12) before giving up on the backend.
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .or_else(|| {
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: true,
        }))
    })
}

impl GpuDockRenderer {
    /// Initializes the GPU offscreen pipeline + per-pixel alpha layered presenter for `hwnd`.
    pub fn new(hwnd: HWND, width: u32, height: u32, atlas: &mut TextureAtlas) -> Result<Self, RenderError> {
        let width = width.max(1);
        let height = height.max(1);

        // Request DX12 exclusively first so Vulkan (vulkan-1.dll / nvoglv64.dll and its
        // background driver threads) is never loaded unless DX12 is completely unavailable.
        let adapter = request_adapter_for_backend(wgpu::Backends::DX12)
            .or_else(|| request_adapter_for_backend(wgpu::Backends::VULKAN))
            .ok_or(RenderError::NoAdapter)?;
        tracing::info!(adapter = ?adapter.get_info(), "dock GPU adapter selected");

        let limits = wgpu::Limits::default().using_resolution(adapter.limits());
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("dock-win11-device"),
                required_features: wgpu::Features::empty(),
                required_limits: limits,
                memory_hints: wgpu::MemoryHints::MemoryUsage,
            },
            None,
        ))
        .map_err(|e| RenderError::Device(e.to_string()))?;

        let format = wgpu::TextureFormat::Bgra8Unorm;
        let (target_texture, target_view, readback_buf) =
            create_offscreen_targets(&device, width, height);
        let layered = LayeredBackbuffer::new(width, height)?;

        // Glass pill pipeline
        let glass_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("glass-pill-shader"),
            source: wgpu::ShaderSource::Wgsl(GLASS_PILL_WGSL.into()),
        });
        let glass_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glass-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let glass_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glass-uniform-buf"),
            size: std::mem::size_of::<GlassPillUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let glass_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glass-bg"),
            layout: &glass_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: glass_uniform_buf.as_entire_binding(),
            }],
        });
        let glass_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glass-pipeline-layout"),
            bind_group_layouts: &[&glass_bgl],
            push_constant_ranges: &[],
        });
        let premul_blend = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        let glass_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("glass-pipeline"),
            layout: Some(&glass_layout),
            vertex: wgpu::VertexState {
                module: &glass_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &glass_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(premul_blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        // Screen uniform + texture atlas bind groups
        let screen_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let screen_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("screen-uniform-buf"),
            size: std::mem::size_of::<ScreenUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let screen_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("screen-bg"),
            layout: &screen_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: screen_uniform_buf.as_entire_binding(),
            }],
        });

        let tex_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("atlas-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let atlas_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dock-icon-atlas"),
            size: wgpu::Extent3d {
                width: atlas.width,
                height: atlas.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let atlas_view = atlas_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let atlas_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let atlas_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atlas-bg"),
            layout: &tex_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&atlas_sampler),
                },
            ],
        });

        // Instanced Sprite pipeline
        let sprite_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sprite-shader"),
            source: wgpu::ShaderSource::Wgsl(SPRITE_WGSL.into()),
        });
        let sprite_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sprite-pipeline-layout"),
            bind_group_layouts: &[&screen_bgl, &tex_bgl],
            push_constant_ranges: &[],
        });
        let sprite_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sprite-pipeline"),
            layout: Some(&sprite_layout),
            vertex: wgpu::VertexState {
                module: &sprite_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<SpriteInstance>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4,
                        1 => Float32x4,
                        2 => Float32x4,
                        3 => Float32x4
                    ],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &sprite_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(premul_blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let initial_cap = 256usize;
        let sprite_instance_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprite-instance-buf"),
            size: (initial_cap * std::mem::size_of::<SpriteInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let thumb_initial_cap = 16usize;
        let thumb_instance_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("thumb-instance-buf"),
            size: (thumb_initial_cap * std::mem::size_of::<SpriteInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mut renderer = Self {
            hwnd,
            width,
            height,
            device,
            queue,
            target_texture,
            target_view,
            readback_buf,
            layered,
            glass_pipeline,
            glass_uniform_buf,
            glass_bind_group,
            sprite_pipeline,
            screen_uniform_buf,
            screen_bind_group,
            tex_bgl,
            atlas_sampler,
            atlas_texture,
            atlas_bind_group,
            sprite_instance_buf,
            sprite_instance_cap: initial_cap,
            thumb_instance_buf,
            thumb_instance_cap: thumb_initial_cap,
            thumbnail_cache: WindowThumbnailCache::new(),
            last_presented: None,
            has_presented_full: false,
            thumbs_dirty: false,
        };
        renderer.sync_atlas(atlas);
        Ok(renderer)
    }

    pub fn upload_thumbnail(&mut self, hwnd: u64, width: u32, height: u32, rgba: &[u8]) {
        self.thumbnail_cache.upload(
            &self.device,
            &self.queue,
            &self.tex_bgl,
            &self.atlas_sampler,
            hwnd,
            width,
            height,
            rgba,
        );
        self.thumbs_dirty = true;
    }

    /// Removes GPU thumbnail textures for closed windows or entries unused for over 30s.
    pub fn prune_thumbnails(&mut self, live_hwnds: &HashSet<u64>) -> Vec<u64> {
        let evicted = self
            .thumbnail_cache
            .prune(live_hwnds, Duration::from_secs(30));
        if !evicted.is_empty() {
            self.thumbs_dirty = true;
        }
        evicted
    }

    /// Forces the next `render` call to present even if the scene signature looks identical
    /// (e.g. after a display or DPI change).
    pub fn invalidate_frame(&mut self) {
        self.last_presented = None;
        self.has_presented_full = false;
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        if width == 0 || height == 0 || (width == self.width && height == self.height) {
            return Ok(());
        }
        let (tex, view, buf) = create_offscreen_targets(&self.device, width, height);
        self.layered = LayeredBackbuffer::new(width, height)?;
        self.width = width;
        self.height = height;
        self.target_texture = tex;
        self.target_view = view;
        self.readback_buf = buf;
        self.last_presented = None;
        self.has_presented_full = false;
        Ok(())
    }

    pub fn sync_atlas(&mut self, atlas: &mut TextureAtlas) {
        if !atlas.is_dirty() {
            return;
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.atlas_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &atlas.pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(atlas.width * 4),
                rows_per_image: Some(atlas.height),
            },
            wgpu::Extent3d {
                width: atlas.width,
                height: atlas.height,
                depth_or_array_layers: 1,
            },
        );
        atlas.mark_uploaded();
    }

    /// Renders `scene` on the GPU and presents per-pixel alpha via `UpdateLayeredWindowIndirect`
    /// (copying and presenting only the dirty bounding rectangle whenever possible).
    pub fn render(&mut self, scene: &DockScene, atlas: &mut TextureAtlas) -> Result<(), RenderError> {
        let atlas_dirty = atlas.is_dirty();
        if frame_unchanged(
            self.last_presented.as_ref(),
            scene,
            atlas_dirty,
            self.thumbs_dirty,
        ) {
            return Ok(());
        }

        let dirty = if self.has_presented_full {
            compute_dirty_rect(
                self.last_presented.as_ref(),
                scene,
                atlas_dirty,
                self.thumbs_dirty,
                self.width,
                self.height,
            )
        } else {
            DirtyRect::full(self.width, self.height)
        };

        self.sync_atlas(atlas);

        self.queue
            .write_buffer(&self.glass_uniform_buf, 0, cast_slice(&[scene.pill_uniform]));
        let screen = ScreenUniform {
            screen_size: scene.pill_uniform.screen_size,
            _pad: [0.0; 2],
        };
        self.queue
            .write_buffer(&self.screen_uniform_buf, 0, cast_slice(&[screen]));

        if scene.sprites.len() > self.sprite_instance_cap {
            self.sprite_instance_cap = scene.sprites.len().next_power_of_two();
            self.sprite_instance_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sprite-instance-buf"),
                size: (self.sprite_instance_cap * std::mem::size_of::<SpriteInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !scene.sprites.is_empty() {
            self.queue
                .write_buffer(&self.sprite_instance_buf, 0, cast_slice(&scene.sprites));
        }

        let mut thumb_instances: Vec<SpriteInstance> =
            Vec::with_capacity(scene.thumbnail_sprites.len());
        let mut thumb_draw_hwnds: Vec<u64> = Vec::with_capacity(scene.thumbnail_sprites.len());
        for &(hwnd, sprite) in &scene.thumbnail_sprites {
            if self.thumbnail_cache.touch(hwnd) {
                thumb_instances.push(sprite);
                thumb_draw_hwnds.push(hwnd);
            }
        }
        if thumb_instances.len() > self.thumb_instance_cap {
            self.thumb_instance_cap = thumb_instances.len().next_power_of_two();
            self.thumb_instance_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("thumb-instance-buf"),
                size: (self.thumb_instance_cap * std::mem::size_of::<SpriteInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !thumb_instances.is_empty() {
            self.queue
                .write_buffer(&self.thumb_instance_buf, 0, cast_slice(&thumb_instances));
        }

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("dock-frame-encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("dock-render-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });

            pass.set_scissor_rect(dirty.x, dirty.y, dirty.width, dirty.height);
            pass.set_pipeline(&self.glass_pipeline);
            pass.set_bind_group(0, &self.glass_bind_group, &[]);
            pass.draw(0..3, 0..1);

            if !scene.sprites.is_empty() {
                pass.set_pipeline(&self.sprite_pipeline);
                pass.set_bind_group(0, &self.screen_bind_group, &[]);
                pass.set_bind_group(1, &self.atlas_bind_group, &[]);
                pass.set_vertex_buffer(0, self.sprite_instance_buf.slice(..));
                pass.draw(0..6, 0..scene.sprites.len() as u32);
            }

            if !thumb_draw_hwnds.is_empty() {
                pass.set_pipeline(&self.sprite_pipeline);
                pass.set_bind_group(0, &self.screen_bind_group, &[]);
                pass.set_vertex_buffer(0, self.thumb_instance_buf.slice(..));
                for (idx, &hwnd) in thumb_draw_hwnds.iter().enumerate() {
                    if let Some(bg) = self.thumbnail_cache.bind_group(hwnd) {
                        pass.set_bind_group(1, bg, &[]);
                        pass.draw(0..6, (idx as u32)..(idx as u32 + 1));
                    }
                }
            }
        }

        let sub_padded_bpr = aligned_bytes_per_row(dirty.width);
        let copy_bytes = (sub_padded_bpr as u64) * (dirty.height as u64);

        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.target_texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: dirty.x,
                    y: dirty.y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(sub_padded_bpr),
                    rows_per_image: Some(dirty.height),
                },
            },
            wgpu::Extent3d {
                width: dirty.width,
                height: dirty.height,
                depth_or_array_layers: 1,
            },
        );

        self.queue.submit(std::iter::once(encoder.finish()));

        let slice = self.readback_buf.slice(..copy_bytes);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| RenderError::Device(format!("map_async recv error: {e}")))?
            .map_err(|e| RenderError::Device(format!("map_async failed: {e}")))?;

        {
            let mapped = slice.get_mapped_range();
            if dirty.is_full(self.width, self.height) {
                crate::scene::copy_padded_bgra_rows(
                    &mapped,
                    self.layered.as_mut_slice(),
                    self.width,
                    self.height,
                    sub_padded_bpr,
                );
            } else {
                copy_padded_bgra_subrect(
                    &mapped,
                    self.layered.as_mut_slice(),
                    self.width,
                    self.height,
                    dirty,
                    sub_padded_bpr,
                );
            }
        }
        self.readback_buf.unmap();

        let present_dirty = if self.has_presented_full && !dirty.is_full(self.width, self.height) {
            Some(dirty)
        } else {
            None
        };
        self.layered.present_to_hwnd(self.hwnd, present_dirty)?;
        self.last_presented = Some(FrameSignature::from_scene(scene));
        self.has_presented_full = true;
        self.thumbs_dirty = false;
        Ok(())
    }
}
