use std::collections::VecDeque;
use std::num::NonZeroU64;
use std::time::Instant;

use anyhow::{anyhow, Result};
use bytemuck::{Pod, Zeroable};
use lineagefs_core::model::GpuCardInstance;
use serde::{Deserialize, Serialize};
use wgpu::util::DeviceExt;

pub const VRAM_CAP_BYTES: u64 = 384 * 1024 * 1024;
pub const MACRO_ATLAS_SIZE: u32 = 4096;
pub const MICRO_SLOT_SIZE: u32 = 512;
pub const MICRO_SLOT_COUNT: usize = 256;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
pub struct TexturePoolStats {
    pub macro_bytes: u64,
    pub micro_bytes: u64,
    pub total_bytes: u64,
    pub budget_bytes: u64,
    pub bc7: bool,
    pub macro_slots: u32,
    pub micro_slots: u32,
}

pub struct VirtualTexturePool {
    pub macro_atlas: wgpu::Texture,
    pub macro_view: wgpu::TextureView,
    pub micro_slots: Vec<wgpu::Texture>,
    pub micro_views: Vec<wgpu::TextureView>,
    pub format: wgpu::TextureFormat,
    pub stats: TexturePoolStats,
    lru: VecDeque<usize>,
}

impl VirtualTexturePool {
    pub fn new(device: &wgpu::Device, features: wgpu::Features) -> Self {
        let bc7 = features.contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let format = if bc7 {
            wgpu::TextureFormat::Bc7RgbaUnorm
        } else {
            wgpu::TextureFormat::Rgba8UnormSrgb
        };
        let macro_atlas = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lineagefs-macro-atlas"),
            size: wgpu::Extent3d {
                width: MACRO_ATLAS_SIZE,
                height: MACRO_ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let macro_view = macro_atlas.create_view(&wgpu::TextureViewDescriptor::default());
        let mut micro_slots = Vec::with_capacity(MICRO_SLOT_COUNT);
        let mut micro_views = Vec::with_capacity(MICRO_SLOT_COUNT);
        for i in 0..MICRO_SLOT_COUNT {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(&format!("lineagefs-micro-slot-{i}")),
                size: wgpu::Extent3d {
                    width: MICRO_SLOT_SIZE,
                    height: MICRO_SLOT_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            micro_views.push(tex.create_view(&wgpu::TextureViewDescriptor::default()));
            micro_slots.push(tex);
        }
        let macro_bytes = texture_bytes(format, MACRO_ATLAS_SIZE, MACRO_ATLAS_SIZE);
        let micro_bytes = texture_bytes(format, MICRO_SLOT_SIZE, MICRO_SLOT_SIZE) * MICRO_SLOT_COUNT as u64;
        let total_bytes = macro_bytes + micro_bytes;
        debug_assert!(total_bytes <= VRAM_CAP_BYTES);
        Self {
            macro_atlas,
            macro_view,
            micro_slots,
            micro_views,
            format,
            stats: TexturePoolStats {
                macro_bytes,
                micro_bytes,
                total_bytes,
                budget_bytes: VRAM_CAP_BYTES,
                bc7,
                macro_slots: 1,
                micro_slots: MICRO_SLOT_COUNT as u32,
            },
            lru: (0..MICRO_SLOT_COUNT).collect(),
        }
    }

    pub fn touch(&mut self, slot: usize) {
        if let Some(pos) = self.lru.iter().position(|s| *s == slot) {
            self.lru.remove(pos);
        }
        self.lru.push_back(slot);
    }

    pub fn next_evict_slot(&mut self) -> usize {
        self.lru.pop_front().unwrap_or(0)
    }

    /// Upload a 4096x4096 BC7 atlas payload (16 MiB).
    pub fn upload_macro_bc7(&self, queue: &wgpu::Queue, data: &[u8]) -> Result<()> {
        if !self.stats.bc7 {
            return Err(anyhow!("BC7 texture compression is not supported by this adapter"));
        }
        let expected = texture_bytes(wgpu::TextureFormat::Bc7RgbaUnorm, MACRO_ATLAS_SIZE, MACRO_ATLAS_SIZE) as usize;
        if data.len() != expected {
            return Err(anyhow!("BC7 atlas must be {expected} bytes, got {}", data.len()));
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.macro_atlas,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some((MACRO_ATLAS_SIZE / 4) * 16),
                rows_per_image: Some(MACRO_ATLAS_SIZE / 4),
            },
            wgpu::Extent3d {
                width: MACRO_ATLAS_SIZE,
                height: MACRO_ATLAS_SIZE,
                depth_or_array_layers: 1,
            },
        );
        Ok(())
    }

    /// Fill the macro atlas with a solid placeholder so the renderer is valid
    /// even before real thumbnails are uploaded.
    pub fn upload_macro_placeholder(&self, queue: &wgpu::Queue) {
        if self.stats.bc7 {
            let rgba = [24u8, 30, 44, 255].repeat(16);
            let settings = texture_compressor::Settings::new(
                texture_compressor::Format::Bc7,
                texture_compressor::Effort::Fast,
            );
            let view = texture_compressor::ImageView::rgba8(&rgba, 4, 4, 16).unwrap();
            let block = texture_compressor::encode(view, &settings).unwrap();
            let blocks = (MACRO_ATLAS_SIZE / 4) as usize * (MACRO_ATLAS_SIZE / 4) as usize;
            let mut data = Vec::with_capacity(blocks * 16);
            for _ in 0..blocks {
                data.extend_from_slice(&block);
            }
            let _ = self.upload_macro_bc7(queue, &data);
        } else {
            let pixels = (MACRO_ATLAS_SIZE * MACRO_ATLAS_SIZE) as usize;
            let mut data = Vec::with_capacity(pixels * 4);
            for _ in 0..pixels {
                data.extend_from_slice(&[24, 30, 44, 255]);
            }
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.macro_atlas,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(MACRO_ATLAS_SIZE * 4),
                    rows_per_image: Some(MACRO_ATLAS_SIZE),
                },
                wgpu::Extent3d {
                    width: MACRO_ATLAS_SIZE,
                    height: MACRO_ATLAS_SIZE,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
}

fn texture_bytes(format: wgpu::TextureFormat, width: u32, height: u32) -> u64 {
    match format {
        wgpu::TextureFormat::Bc7RgbaUnorm | wgpu::TextureFormat::Bc7RgbaUnormSrgb => {
            let bw = (width as u64 + 3) / 4;
            let bh = (height as u64 + 3) / 4;
            bw * bh * 16
        }
        _ => width as u64 * height as u64 * 4,
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct CameraUniform {
    center: [f32; 2],
    zoom: f32,
    _pad: f32,
    viewport: [f32; 2],
    time: f32,
    lod: f32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct DiffUniform {
    center: [f32; 2],
    zoom: f32,
    _pad: f32,
    viewport: [f32; 2],
    wipe: f32,
    _pad2: f32,
    rect: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct DrawIndexedIndirect {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct OverlayVertex {
    pub pos: [f32; 2],
    pub color: [f32; 4],
}

#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub center_x: f32,
    pub center_y: f32,
    pub zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            center_x: 0.0,
            center_y: 0.0,
            zoom: 1.0,
        }
    }
}

pub struct DiffTextures {
    pub a: wgpu::Texture,
    pub b: wgpu::Texture,
    pub a_view: wgpu::TextureView,
    pub b_view: wgpu::TextureView,
    pub size: u32,
}

impl DiffTextures {
    pub fn from_rgba(device: &wgpu::Device, queue: &wgpu::Queue, a: &[u8], b: &[u8], size: u32) -> Self {
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let make = |label: &str, data: &[u8]| {
            let tex = device.create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size,
                        height: size,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                data,
            );
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            (tex, view)
        };
        let (a_tex, a_view) = make("lineagefs-diff-a", a);
        let (b_tex, b_view) = make("lineagefs-diff-b", b);
        Self {
            a: a_tex,
            b: b_tex,
            a_view,
            b_view,
            size,
        }
    }
}

pub struct DiffFrame<'a> {
    pub textures: &'a DiffTextures,
    pub wipe: f32,
    /// World-space rect: [center_x, center_y, width, height].
    pub rect: [f32; 4],
}

pub struct FrameInput<'a> {
    pub camera: Camera,
    pub instances: &'a [GpuCardInstance],
    pub island_vertices: &'a [OverlayVertex],
    pub arc_vertices: &'a [OverlayVertex],
    pub diff: Option<DiffFrame<'a>>,
    pub time: f32,
    pub lod: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameStats {
    pub cpu_ms: f64,
    pub gpu_ms: Option<f64>,
    pub instances: usize,
    pub island_vertices: usize,
    pub arc_vertices: usize,
    pub vram_bytes: u64,
    pub vram_cap_bytes: u64,
    pub bc7: bool,
    pub timestamp_query: bool,
}

pub struct LightTableRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    pool: VirtualTexturePool,
    card_pipeline: wgpu::RenderPipeline,
    overlay_pipeline: wgpu::RenderPipeline,
    diff_pipeline: wgpu::RenderPipeline,
    card_bind_group: wgpu::BindGroup,
    camera_bind_group: wgpu::BindGroup,
    camera_buffer: wgpu::Buffer,
    diff_uniform_buffer: wgpu::Buffer,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    overlay_buffer: wgpu::Buffer,
    overlay_capacity: usize,
    index_buffer: wgpu::Buffer,
    indirect_buffer: wgpu::Buffer,
    output_texture: wgpu::Texture,
    output_view: wgpu::TextureView,
    timestamp_query: Option<wgpu::QuerySet>,
    timestamp_resolve: Option<wgpu::Buffer>,
    timestamp_readback: Option<wgpu::Buffer>,
    sampler: wgpu::Sampler,
}

impl LightTableRenderer {
    pub fn new_headless(width: u32, height: u32) -> Result<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|e| anyhow!("no wgpu adapter: {e}"))?;
        let available = adapter.features();
        let mut required = wgpu::Features::empty();
        if available.contains(wgpu::Features::TEXTURE_COMPRESSION_BC) {
            required |= wgpu::Features::TEXTURE_COMPRESSION_BC;
        }
        if available.contains(wgpu::Features::TIMESTAMP_QUERY) {
            required |= wgpu::Features::TIMESTAMP_QUERY;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("lineagefs-gpu"),
            required_features: required,
            required_limits: wgpu::Limits::default(),
            ..Default::default()
        }))
        .map_err(|e| anyhow!("request_device failed: {e}"))?;
        let info = adapter.get_info();
        eprintln!(
            "lineagefs-gpu adapter: {} ({:?}, {:?}) bc7={} timestamp={}",
            info.name,
            info.backend,
            info.device_type,
            required.contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
            required.contains(wgpu::Features::TIMESTAMP_QUERY)
        );
        Self::new(device, queue, wgpu::TextureFormat::Rgba8UnormSrgb, width, height, required)
    }

    pub fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        features: wgpu::Features,
    ) -> Result<Self> {
        let pool = VirtualTexturePool::new(&device, features);
        pool.upload_macro_placeholder(&queue);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lineagefs-atlas-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lineagefs-camera"),
            size: std::mem::size_of::<CameraUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let diff_uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lineagefs-diff-uniform"),
            size: std::mem::size_of::<DiffUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let card_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lineagefs-card-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(std::mem::size_of::<CameraUniform>() as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let camera_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lineagefs-camera-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(std::mem::size_of::<CameraUniform>() as u64),
                },
                count: None,
            }],
        });
        let diff_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lineagefs-diff-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(std::mem::size_of::<CameraUniform>() as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(std::mem::size_of::<DiffUniform>() as u64),
                    },
                    count: None,
                },
            ],
        });

        let card_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lineagefs-card-bg"),
            layout: &card_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&pool.macro_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lineagefs-camera-bg"),
            layout: &camera_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            }],
        });

        let card_guard = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let card_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lineagefs-card-shader"),
            source: wgpu::ShaderSource::Wgsl(CARD_SHADER.into()),
        });
        if let Some(err) = pollster::block_on(card_guard.pop()) {
            eprintln!("card shader validation: {err}");
        }
        let info = pollster::block_on(card_shader.get_compilation_info());
        for m in info.messages { eprintln!("card shader info: {m:?}"); }
        let overlay_guard = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let overlay_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lineagefs-overlay-shader"),
            source: wgpu::ShaderSource::Wgsl(OVERLAY_SHADER.into()),
        });
        if let Some(err) = pollster::block_on(overlay_guard.pop()) {
            eprintln!("overlay shader validation: {err}");
        }
        let info = pollster::block_on(overlay_shader.get_compilation_info());
        for m in info.messages { eprintln!("overlay shader info: {m:?}"); }
        let diff_guard = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let diff_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lineagefs-diff-shader"),
            source: wgpu::ShaderSource::Wgsl(DIFF_SHADER.into()),
        });
        if let Some(err) = pollster::block_on(diff_guard.pop()) {
            eprintln!("diff shader validation: {err}");
        }
        let info = pollster::block_on(diff_shader.get_compilation_info());
        for m in info.messages { eprintln!("diff shader info: {m:?}"); }

        let card_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lineagefs-card-layout"),
            bind_group_layouts: &[Some(&card_bgl)],
            immediate_size: 0,
        });
        let overlay_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lineagefs-overlay-layout"),
            bind_group_layouts: &[Some(&camera_bgl)],
            immediate_size: 0,
        });
        let diff_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lineagefs-diff-layout"),
            bind_group_layouts: &[Some(&diff_bgl)],
            immediate_size: 0,
        });

        let card_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lineagefs-card-pipeline"),
            layout: Some(&card_layout),
            vertex: wgpu::VertexState {
                module: &card_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GpuCardInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x2,
                            offset: 0,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x2,
                            offset: 8,
                            shader_location: 1,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 16,
                            shader_location: 2,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Uint32,
                            offset: 32,
                            shader_location: 3,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Uint32,
                            offset: 36,
                            shader_location: 4,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Uint32x2,
                            offset: 40,
                            shader_location: 5,
                        },
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &card_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let overlay_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lineagefs-overlay-pipeline"),
            layout: Some(&overlay_layout),
            vertex: wgpu::VertexState {
                module: &overlay_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<OverlayVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x2,
                            offset: 0,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 8,
                            shader_location: 1,
                        },
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &overlay_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let diff_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lineagefs-diff-pipeline"),
            layout: Some(&diff_layout),
            vertex: wgpu::VertexState {
                module: &diff_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &diff_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lineagefs-instances"),
            size: (std::mem::size_of::<GpuCardInstance>() * 1024) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let overlay_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lineagefs-overlay"),
            size: (std::mem::size_of::<OverlayVertex>() * 4096) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("lineagefs-indices"),
            contents: bytemuck::cast_slice(&[0u32, 1, 2, 0, 2, 3]),
            usage: wgpu::BufferUsages::INDEX,
        });
        let indirect_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lineagefs-indirect"),
            size: std::mem::size_of::<DrawIndexedIndirect>() as u64,
            usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let (output_texture, output_view) = create_output(&device, format, width, height);

        let timestamp_query = if features.contains(wgpu::Features::TIMESTAMP_QUERY) {
            Some(device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("lineagefs-timestamps"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }))
        } else {
            None
        };
        let timestamp_resolve = timestamp_query.as_ref().map(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lineagefs-timestamp-resolve"),
                size: 16,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            })
        });
        let timestamp_readback = timestamp_query.as_ref().map(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lineagefs-timestamp-readback"),
                size: 16,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });

        Ok(Self {
            device,
            queue,
            format,
            width,
            height,
            pool,
            card_pipeline,
            overlay_pipeline,
            diff_pipeline,
            card_bind_group,
            camera_bind_group,
            camera_buffer,
            diff_uniform_buffer,
            instance_buffer,
            instance_capacity: 1024,
            overlay_buffer,
            overlay_capacity: 4096,
            index_buffer,
            indirect_buffer,
            output_texture,
            output_view,
            timestamp_query,
            timestamp_resolve,
            timestamp_readback,
            sampler,
        })
    }

    pub fn pool_stats(&self) -> TexturePoolStats {
        self.pool.stats
    }

    pub fn upload_macro_bc7(&self, data: &[u8]) -> Result<()> {
        self.pool.upload_macro_bc7(&self.queue, data)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 || (width == self.width && height == self.height) {
            return;
        }
        self.width = width;
        self.height = height;
        let (tex, view) = create_output(&self.device, self.format, width, height);
        self.output_texture = tex;
        self.output_view = view;
    }

    pub fn output_view(&self) -> &wgpu::TextureView {
        &self.output_view
    }

    fn ensure_instance_capacity(&mut self, needed: usize) {
        if needed <= self.instance_capacity {
            return;
        }
        let cap = needed.next_power_of_two().max(1024);
        self.instance_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lineagefs-instances"),
            size: (std::mem::size_of::<GpuCardInstance>() * cap) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.instance_capacity = cap;
    }

    fn ensure_overlay_capacity(&mut self, needed: usize) {
        if needed <= self.overlay_capacity {
            return;
        }
        let cap = needed.next_power_of_two().max(4096);
        self.overlay_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lineagefs-overlay"),
            size: (std::mem::size_of::<OverlayVertex>() * cap) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.overlay_capacity = cap;
    }

    pub fn render_frame(&mut self, input: &FrameInput<'_>) -> Result<FrameStats> {
        let started = Instant::now();
        let camera = CameraUniform {
            center: [input.camera.center_x, input.camera.center_y],
            zoom: input.camera.zoom.max(0.0001),
            _pad: 0.0,
            viewport: [self.width as f32, self.height as f32],
            time: input.time,
            lod: input.lod,
        };
        self.queue.write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&camera));

        self.ensure_instance_capacity(input.instances.len());
        if !input.instances.is_empty() {
            self.queue.write_buffer(&self.instance_buffer, 0, bytemuck::cast_slice(input.instances));
        }
        let indirect = DrawIndexedIndirect {
            index_count: 6,
            instance_count: input.instances.len() as u32,
            first_index: 0,
            base_vertex: 0,
            first_instance: 0,
        };
        self.queue.write_buffer(&self.indirect_buffer, 0, bytemuck::bytes_of(&indirect));

        let island_len = input.island_vertices.len();
        let arc_len = input.arc_vertices.len();
        let overlay_len = island_len + arc_len;
        self.ensure_overlay_capacity(overlay_len);
        if overlay_len > 0 {
            let mut combined = Vec::with_capacity(overlay_len);
            combined.extend_from_slice(input.island_vertices);
            combined.extend_from_slice(input.arc_vertices);
            self.queue.write_buffer(&self.overlay_buffer, 0, bytemuck::cast_slice(&combined));
        }

        let diff_bind_group = if let Some(diff) = &input.diff {
            let uniform = DiffUniform {
                center: [input.camera.center_x, input.camera.center_y],
                zoom: input.camera.zoom.max(0.0001),
                _pad: 0.0,
                viewport: [self.width as f32, self.height as f32],
                wipe: diff.wipe.clamp(0.0, 1.0),
                _pad2: 0.0,
                rect: diff.rect,
            };
            self.queue.write_buffer(&self.diff_uniform_buffer, 0, bytemuck::bytes_of(&uniform));
            let layout = self.diff_pipeline.get_bind_group_layout(0);
            Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lineagefs-diff-bg"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.camera_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&diff.textures.a_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&diff.textures.b_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: self.diff_uniform_buffer.as_entire_binding(),
                    },
                ],
            }))
        } else {
            None
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("lineagefs-frame") });
        {
            let timestamp_writes = self.timestamp_query.as_ref().map(|qs| wgpu::RenderPassTimestampWrites {
                query_set: qs,
                beginning_of_pass_write_index: Some(0),
                end_of_pass_write_index: Some(1),
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lineagefs-light-table-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.output_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.027,
                            g: 0.039,
                            b: 0.071,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if island_len > 0 {
                pass.set_pipeline(&self.overlay_pipeline);
                pass.set_bind_group(0, &self.camera_bind_group, &[]);
                pass.set_vertex_buffer(0, self.overlay_buffer.slice(..));
                pass.draw(0..island_len as u32, 0..1);
            }
            if !input.instances.is_empty() {
                pass.set_pipeline(&self.card_pipeline);
                pass.set_bind_group(0, &self.card_bind_group, &[]);
                pass.set_vertex_buffer(0, self.instance_buffer.slice(..));
                pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed_indirect(&self.indirect_buffer, 0);
            }
            if arc_len > 0 {
                pass.set_pipeline(&self.overlay_pipeline);
                pass.set_bind_group(0, &self.camera_bind_group, &[]);
                pass.set_vertex_buffer(0, self.overlay_buffer.slice(..));
                pass.draw(island_len as u32..(island_len + arc_len) as u32, 0..1);
            }
            if let Some(bg) = &diff_bind_group {
                pass.set_pipeline(&self.diff_pipeline);
                pass.set_bind_group(0, bg, &[]);
                pass.draw(0..6, 0..1);
            }
        }
        if let (Some(qs), Some(resolve)) = (&self.timestamp_query, &self.timestamp_resolve) {
            encoder.resolve_query_set(qs, 0..2, resolve, 0);
            if let Some(readback) = &self.timestamp_readback {
                encoder.copy_buffer_to_buffer(resolve, 0, readback, 0, 16);
            }
        }
        self.queue.submit(Some(encoder.finish()));
        self.device.poll(wgpu::PollType::wait_indefinitely())?;

        let gpu_ms = if let (Some(qs), Some(readback)) = (&self.timestamp_query, &self.timestamp_readback) {
            let _ = qs;
            let (tx, rx) = std::sync::mpsc::channel();
            readback.slice(..).map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
            let _ = rx.recv();
            let data = readback.slice(..).get_mapped_range().unwrap();
            let ts: &[u64] = bytemuck::cast_slice(&data);
            let ms = if ts.len() >= 2 && ts[1] >= ts[0] {
                Some((ts[1] - ts[0]) as f64 / 1_000_000.0)
            } else {
                None
            };
            drop(data);
            readback.unmap();
            ms
        } else {
            None
        };

        Ok(FrameStats {
            cpu_ms: started.elapsed().as_secs_f64() * 1000.0,
            gpu_ms,
            instances: input.instances.len(),
            island_vertices: island_len,
            arc_vertices: arc_len,
            vram_bytes: self.pool.stats.total_bytes,
            vram_cap_bytes: VRAM_CAP_BYTES,
            bc7: self.pool.stats.bc7,
            timestamp_query: self.timestamp_query.is_some(),
        })
    }
}

fn create_output(device: &wgpu::Device, format: wgpu::TextureFormat, width: u32, height: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("lineagefs-output"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

/// Build a glowing cubic Bezier arc as triangle-list overlay vertices.
pub fn build_bezier_arc(start: [f32; 2], end: [f32; 2], color: [f32; 4], width: f32) -> Vec<OverlayVertex> {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 1e-3 {
        return Vec::new();
    }
    let nx = -dy / dist;
    let ny = dx / dist;
    let curve = (dist * 0.18).min(260.0);
    let c1 = [start[0] + dx * 0.28 + nx * curve, start[1] + dy * 0.28 + ny * curve];
    let c2 = [start[0] + dx * 0.72 + nx * curve, start[1] + dy * 0.72 + ny * curve];
    let segments = 28usize;
    let mut pts = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let t = i as f32 / segments as f32;
        let u = 1.0 - t;
        let x = u * u * u * start[0] + 3.0 * u * u * t * c1[0] + 3.0 * u * t * t * c2[0] + t * t * t * end[0];
        let y = u * u * u * start[1] + 3.0 * u * u * t * c1[1] + 3.0 * u * t * t * c2[1] + t * t * t * end[1];
        pts.push([x, y]);
    }
    let mut out = Vec::new();
    let layers = [(width * 3.2, 0.10), (width * 1.8, 0.28), (width * 0.75, 0.95)];
    for (w, a) in layers {
        let c = [color[0], color[1], color[2], color[3] * a];
        push_ribbon(&mut out, &pts, w, c);
    }
    out
}

/// Build filled island polygon + outline as overlay triangles.
pub fn build_island_overlay(polygon: &[(f64, f64)], fill: [f32; 4], outline: [f32; 4], width: f32) -> Vec<OverlayVertex> {
    if polygon.len() < 3 {
        return Vec::new();
    }
    let pts: Vec<[f32; 2]> = polygon.iter().map(|(x, y)| [*x as f32, *y as f32]).collect();
    let mut cx = 0.0f32;
    let mut cy = 0.0f32;
    for p in &pts {
        cx += p[0];
        cy += p[1];
    }
    cx /= pts.len() as f32;
    cy /= pts.len() as f32;
    let mut out = Vec::new();
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        out.push(OverlayVertex { pos: [cx, cy], color: fill });
        out.push(OverlayVertex { pos: a, color: fill });
        out.push(OverlayVertex { pos: b, color: fill });
    }
    let mut closed = pts.clone();
    closed.push(pts[0]);
    push_ribbon(&mut out, &closed, width, outline);
    out
}

fn push_ribbon(out: &mut Vec<OverlayVertex>, pts: &[[f32; 2]], width: f32, color: [f32; 4]) {
    if pts.len() < 2 {
        return;
    }
    let half = width * 0.5;
    for w in pts.windows(2) {
        let p0 = w[0];
        let p1 = w[1];
        let dx = p1[0] - p0[0];
        let dy = p1[1] - p0[1];
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-4 {
            continue;
        }
        let nx = -dy / len * half;
        let ny = dx / len * half;
        let a = [p0[0] + nx, p0[1] + ny];
        let b = [p0[0] - nx, p0[1] - ny];
        let c = [p1[0] + nx, p1[1] + ny];
        let d = [p1[0] - nx, p1[1] - ny];
        out.push(OverlayVertex { pos: a, color });
        out.push(OverlayVertex { pos: b, color });
        out.push(OverlayVertex { pos: c, color });
        out.push(OverlayVertex { pos: b, color });
        out.push(OverlayVertex { pos: d, color });
        out.push(OverlayVertex { pos: c, color });
    }
}

const CARD_SHADER: &str = r#"
struct Camera {
    center: vec2<f32>,
    zoom: f32,
    _pad: f32,
    viewport: vec2<f32>,
    time: f32,
    lod: f32,
};
@group(0) @binding(0) var<uniform> cam: Camera;
@group(0) @binding(1) var atlas_tex: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;

struct Instance {
    @location(0) world_pos: vec2<f32>,
    @location(1) card_size: vec2<f32>,
    @location(2) atlas_uv_rect: vec4<f32>,
    @location(3) stack_depth: u32,
    @location(4) highlight_state: u32,
    @location(5) id_pad: vec2<u32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) local: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) @interpolate(flat) highlight: u32,
    @location(4) @interpolate(flat) stack_depth: u32,
    @location(5) screen: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: Instance) -> VsOut {
    var corners = array<vec2<f32>, 4>(
        vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, -0.5),
        vec2<f32>(0.5, 0.5), vec2<f32>(-0.5, 0.5)
    );
    let c = corners[vi];
    let world = inst.world_pos + c * inst.card_size;
    let screen = (world - cam.center) * cam.zoom + cam.viewport * 0.5;
    let clip = vec2<f32>(screen.x / cam.viewport.x * 2.0 - 1.0, 1.0 - screen.y / cam.viewport.y * 2.0);
    var out: VsOut;
    out.clip = vec4<f32>(clip, 0.0, 1.0);
    let uv_t = c + vec2<f32>(0.5, 0.5);
    out.uv = mix(inst.atlas_uv_rect.xy, inst.atlas_uv_rect.zw, uv_t);
    out.local = uv_t;
    out.highlight = inst.highlight_state;
    out.stack_depth = inst.stack_depth;
    out.screen = screen;
    var col = vec4<f32>(0.0);
    if (inst.highlight_state == 1u) {
        col = vec4<f32>(1.0, 0.95, 0.82, 1.0);
    } else if (inst.highlight_state == 2u) {
        col = vec4<f32>(0.961, 0.620, 0.043, 1.0);
    } else if (inst.highlight_state == 3u) {
        col = vec4<f32>(0.024, 0.714, 0.831, 1.0);
    }
    out.color = col;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let p = (in.local - vec2<f32>(0.5, 0.5)) * 2.0;
    let r = 0.16;
    let q = abs(p) - vec2<f32>(1.0 - r, 1.0 - r);
    let sd = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
    let alpha = 1.0 - smoothstep(-0.03, 0.03, sd);
    var tex = textureSample(atlas_tex, atlas_sampler, in.uv);
    if (in.stack_depth > 1u) {
        let edge = max(smoothstep(0.78, 0.98, in.local.x), smoothstep(0.78, 0.98, in.local.y));
        tex = vec4<f32>(mix(tex.rgb, vec3<f32>(0.02, 0.03, 0.05), edge * 0.72), tex.a);
    }
    let lum = dot(tex.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let lod_mix = clamp((0.45 - cam.lod) * 1.2, 0.0, 0.45);
    var rgb = mix(tex.rgb, vec3<f32>(lum * 0.8 + 0.08, lum * 0.85 + 0.10, lum * 0.95 + 0.14), lod_mix);
    let border = smoothstep(-0.16, -0.08, sd) * (1.0 - smoothstep(-0.08, -0.02, sd));
    if (in.highlight != 0u) {
        rgb = mix(rgb, in.color.rgb, 0.22);
        rgb = mix(rgb, in.color.rgb, border * 0.95);
    } else {
        rgb = mix(rgb, vec3<f32>(0.55, 0.65, 0.8), border * 0.35);
    }
    if (alpha <= 0.001) {
        discard;
    }
    return vec4<f32>(rgb, alpha);
}
"#;

const OVERLAY_SHADER: &str = r#"
struct Camera {
    center: vec2<f32>,
    zoom: f32,
    _pad: f32,
    viewport: vec2<f32>,
    time: f32,
    lod: f32,
};
@group(0) @binding(0) var<uniform> cam: Camera;

struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) color: vec4<f32>,
};
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    let screen = (in.pos - cam.center) * cam.zoom + cam.viewport * 0.5;
    let clip = vec2<f32>(screen.x / cam.viewport.x * 2.0 - 1.0, 1.0 - screen.y / cam.viewport.y * 2.0);
    var out: VsOut;
    out.clip = vec4<f32>(clip, 0.0, 1.0);
    out.color = in.color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return in.color;
}
"#;

const DIFF_SHADER: &str = r#"
struct Camera {
    center: vec2<f32>,
    zoom: f32,
    _pad: f32,
    viewport: vec2<f32>,
    time: f32,
    lod: f32,
};
struct Diff {
    center: vec2<f32>,
    zoom: f32,
    _pad: f32,
    viewport: vec2<f32>,
    wipe: f32,
    _pad2: f32,
    rect: vec4<f32>,
};
@group(0) @binding(0) var<uniform> cam: Camera;
@group(0) @binding(1) var tex_a: texture_2d<f32>;
@group(0) @binding(2) var tex_b: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var<uniform> diff: Diff;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) screen: vec2<f32>,
    @location(2) local: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    var corners = array<vec2<f32>, 4>(
        vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, -0.5),
        vec2<f32>(0.5, 0.5), vec2<f32>(-0.5, 0.5)
    );
    let c = corners[vi];
    let world = diff.rect.xy + c * diff.rect.zw;
    let screen = (world - cam.center) * cam.zoom + cam.viewport * 0.5;
    let clip = vec2<f32>(screen.x / cam.viewport.x * 2.0 - 1.0, 1.0 - screen.y / cam.viewport.y * 2.0);
    var out: VsOut;
    out.clip = vec4<f32>(clip, 0.0, 1.0);
    out.uv = c + vec2<f32>(0.5, 0.5);
    out.screen = screen;
    out.local = c + vec2<f32>(0.5, 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let a = textureSample(tex_a, samp, in.uv);
    let b = textureSample(tex_b, samp, in.uv);
    let wipe_x = diff.wipe * cam.viewport.x;
    let use_b = step(wipe_x, in.screen.x);
    var col = mix(a.rgb, b.rgb, use_b);
    let d = abs(a.rgb - b.rgb);
    let diff_mask = step(0.08, max(d.r, max(d.g, d.b)));
    let near_wipe = 1.0 - smoothstep(0.0, 48.0, abs(in.screen.x - wipe_x));
    col = mix(col, vec3<f32>(1.0, 0.35, 0.25), diff_mask * near_wipe * 0.55);
    let line = 1.0 - smoothstep(0.0, 2.5, abs(in.screen.x - wipe_x));
    col = mix(col, vec3<f32>(1.0, 0.82, 0.35), line);
    let p = (in.local - vec2<f32>(0.5, 0.5)) * 2.0;
    let r = 0.08;
    let q = abs(p) - vec2<f32>(1.0 - r, 1.0 - r);
    let sd = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
    let alpha = 1.0 - smoothstep(-0.02, 0.02, sd);
    if (alpha <= 0.001) {
        discard;
    }
    return vec4<f32>(col, alpha);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vram_budget_is_under_384mb() {
        // BC7: 16 MiB macro + 256 * 256 KiB micro = 80 MiB.
        let macro_b = texture_bytes(wgpu::TextureFormat::Bc7RgbaUnorm, MACRO_ATLAS_SIZE, MACRO_ATLAS_SIZE);
        let micro_b = texture_bytes(wgpu::TextureFormat::Bc7RgbaUnorm, MICRO_SLOT_SIZE, MICRO_SLOT_SIZE) * MICRO_SLOT_COUNT as u64;
        assert_eq!(macro_b, 16 * 1024 * 1024);
        assert_eq!(micro_b, 64 * 1024 * 1024);
        assert!(macro_b + micro_b <= VRAM_CAP_BYTES);
        // RGBA8 fallback: 64 MiB + 256 MiB = 320 MiB, still under 384 MiB.
        let macro_rgba = texture_bytes(wgpu::TextureFormat::Rgba8UnormSrgb, MACRO_ATLAS_SIZE, MACRO_ATLAS_SIZE);
        let micro_rgba = texture_bytes(wgpu::TextureFormat::Rgba8UnormSrgb, MICRO_SLOT_SIZE, MICRO_SLOT_SIZE) * MICRO_SLOT_COUNT as u64;
        assert!(macro_rgba + micro_rgba <= VRAM_CAP_BYTES);
    }

    #[test]
    fn bezier_arc_and_island_overlay_build_triangles() {
        let arc = build_bezier_arc([0.0, 0.0], [300.0, 120.0], [0.961, 0.620, 0.043, 1.0], 2.0);
        assert!(!arc.is_empty());
        assert_eq!(arc.len() % 3, 0);
        let island = build_island_overlay(
            &[(0.0, 0.0), (200.0, 0.0), (200.0, 200.0), (0.0, 200.0)],
            [0.1, 0.2, 0.3, 0.08],
            [0.3, 0.4, 0.5, 0.5],
            2.0,
        );
        assert!(!island.is_empty());
        assert_eq!(island.len() % 3, 0);
    }

    #[test]
    fn headless_render_100k_instances() {
        let mut renderer = match LightTableRenderer::new_headless(1920, 1080) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("skipping GPU test: {e}");
                return;
            }
        };
        let mut instances = Vec::with_capacity(100_000);
        for i in 0..100_000u32 {
            let col = i % 256;
            let row = i / 256;
            instances.push(GpuCardInstance {
                world_pos: [col as f32 * 110.0, row as f32 * 86.0],
                card_size: [96.0, 72.0],
                atlas_uv_rect: [0.0, 0.0, 1.0 / 64.0, 1.0 / 64.0],
                stack_depth: if i % 7 == 0 { 3 } else { 1 },
                highlight_state: if i == 42 { 2 } else { 0 },
                _padding: [i, 0],
            });
        }
        let arcs = build_bezier_arc([0.0, 0.0], [800.0, 400.0], [0.024, 0.714, 0.831, 1.0], 2.0);
        let islands = build_island_overlay(
            &[(-100.0, -100.0), (2000.0, -100.0), (2000.0, 2000.0), (-100.0, 2000.0)],
            [0.1, 0.2, 0.3, 0.05],
            [0.3, 0.4, 0.5, 0.4],
            2.0,
        );
        let input = FrameInput {
            camera: Camera {
                center_x: 1000.0,
                center_y: 1000.0,
                zoom: 0.5,
            },
            instances: &instances,
            island_vertices: &islands,
            arc_vertices: &arcs,
            diff: None,
            time: 0.0,
            lod: 0.5,
        };
        let mut frames = Vec::new();
        for _ in 0..10 {
            let stats = renderer.render_frame(&input).unwrap();
            assert_eq!(stats.instances, 100_000);
            assert!(stats.vram_bytes <= VRAM_CAP_BYTES);
            frames.push(stats);
        }
        let avg_cpu: f64 = frames.iter().map(|f| f.cpu_ms).sum::<f64>() / frames.len() as f64;
        let gpu_vals: Vec<f64> = frames.iter().filter_map(|f| f.gpu_ms).collect();
        eprintln!(
            "100k headless: avg_cpu={avg_cpu:.2}ms gpu_avg={:?} vram={}MB bc7={}",
            gpu_vals.iter().sum::<f64>() / gpu_vals.len().max(1) as f64,
            frames[0].vram_bytes / (1024 * 1024),
            frames[0].bc7
        );
        assert!(avg_cpu < 16.6, "avg frame {avg_cpu}ms exceeds 16.6ms");
    }
}
