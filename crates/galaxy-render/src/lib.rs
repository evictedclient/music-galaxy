//! GPU-accelerated wgpu renderer for Music Galaxy.
//!
//! The renderer is deliberately music-agnostic: it takes a `UniverseLayout`,
//! the current `CameraFrame`, an `AudioFrame`, selection ids and constellation
//! segments, and draws the universe. All wgpu objects are created from a device
//! passed in by the caller, so the same renderer works inside eframe and in
//! headless preview tools.

mod types;

use std::borrow::Cow;
use std::f32::consts::TAU;
use std::num::NonZeroU64;
use std::sync::mpsc;

use bytemuck::Pod;
use galaxy_audio::AudioFrame;
use galaxy_core::camera::smoothstep;
use galaxy_core::palette::{palette, srgb_to_linear};
use galaxy_core::{CameraFrame, NodeKind, UniverseLayout, VisualSettings};
use galaxy_generator::{
    galaxy_dust, galaxy_nebulae, planet_ring, starfield, surface_params, NebulaPuff, PlanetRing,
    SurfaceStyle,
};
use glam::{Vec2, Vec3};
use wgpu::util::DeviceExt;

pub use types::*;

const SCENE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Stars uploaded to the GPU. Density settings cull dimmer stars in the vertex
/// shader, so this is the ceiling at maximum density rather than a fixed count.
pub const STAR_COUNT: usize = 210_000;
/// Dust particles generated per galaxy.
pub const DUST_PER_GALAXY: usize = 1_100;
/// Orbit polyline segments per circle.
const ORBIT_SEGMENTS: u32 = 128;
/// Ring quad segments per annulus.
const RING_SEGMENTS: u32 = 72;

// ---- Shader sources (shared globals block prepended where needed) ----
const GLOBALS_WGSL: &str = include_str!("shaders/globals.wgsl");
const SKY_WGSL: &str = include_str!("shaders/sky.wgsl");
const STARS_WGSL: &str = include_str!("shaders/stars.wgsl");
const BODIES_WGSL: &str = include_str!("shaders/bodies.wgsl");
const RINGS_WGSL: &str = include_str!("shaders/rings.wgsl");
const ORBITS_WGSL: &str = include_str!("shaders/orbits.wgsl");
const LINKS_WGSL: &str = include_str!("shaders/links.wgsl");
const SPRITES_WGSL: &str = include_str!("shaders/sprites.wgsl");
const POST_WGSL: &str = include_str!("shaders/post.wgsl");

/// One constellation segment in world space.
#[derive(Clone, Copy, Debug)]
pub struct ConstellationLine {
    pub a: Vec3,
    pub b: Vec3,
    pub color: [f32; 3],
}

/// Everything the renderer needs for one frame.
pub struct SceneInput<'a> {
    pub layout: &'a UniverseLayout,
    pub settings: &'a VisualSettings,
    pub camera: CameraFrame,
    /// Seconds since application start (or an authored preview time).
    pub time: f32,
    pub audio: &'a AudioFrame,
    /// Index into `layout.nodes`.
    pub selected: Option<usize>,
    pub hovered: Option<usize>,
    pub constellation_lines: &'a [ConstellationLine],
    /// Output texture size in physical pixels.
    pub target_size: [u32; 2],
}

/// Create a headless wgpu device for preview rendering and tests.
pub fn create_headless_device() -> Result<(wgpu::Device, wgpu::Queue), String> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .ok_or_else(|| "no compatible graphics adapter was found".to_string())?;
    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("music-galaxy-headless"),
            required_features: wgpu::Features::empty(),
            required_limits: adapter.limits(),
            memory_hints: wgpu::MemoryHints::Performance,
        },
        None,
    ))
    .map_err(|e| format!("could not create graphics device: {e}"))?;
    Ok((device, queue))
}

/// A growable GPU vertex buffer whose contents are rewritten every frame.
struct DynamicBuffer {
    buffer: wgpu::Buffer,
    capacity: usize,
}

impl DynamicBuffer {
    fn new_typed<T>(device: &wgpu::Device, label: &'static str, capacity: usize) -> Self {
        let cap = capacity.max(1);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: (cap * std::mem::size_of::<T>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            buffer,
            capacity: cap,
        }
    }

    fn upload<T: Pod>(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[T]) {
        if data.is_empty() {
            return;
        }
        if data.len() > self.capacity {
            let cap = data.len().next_power_of_two().max(64);
            self.buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("music-galaxy-dynamic"),
                size: (cap * std::mem::size_of::<T>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.capacity = cap;
        }
        queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(data));
    }
}

/// The complete universe renderer. Holds pipelines, static GPU resources,
/// generated scene data and offscreen targets.
pub struct UniverseRenderer {
    post_texture_layout: wgpu::BindGroupLayout,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    sampler: wgpu::Sampler,

    sky_pipeline: wgpu::RenderPipeline,
    star_pipeline: wgpu::RenderPipeline,
    body_pipeline: wgpu::RenderPipeline,
    ring_pipeline: wgpu::RenderPipeline,
    orbit_pipeline: wgpu::RenderPipeline,
    link_pipeline: wgpu::RenderPipeline,
    sprite_pipeline: wgpu::RenderPipeline,
    bright_pipeline: wgpu::RenderPipeline,
    down_pipeline: wgpu::RenderPipeline,
    blur_h_pipeline: wgpu::RenderPipeline,
    blur_v_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,

    star_buffer: wgpu::Buffer,
    star_count: u32,
    sphere_vertex_buffer: wgpu::Buffer,
    sphere_index_buffer: wgpu::Buffer,
    sphere_index_count: u32,

    nebulae: Vec<NebulaPuff>,
    dust: Vec<galaxy_generator::DustParticle>,

    bodies: Vec<BodyInstance>,
    rings: Vec<RingInstance>,
    orbits: Vec<OrbitInstance>,
    sprites: Vec<SpriteInstance>,
    links: Vec<LinkVertex>,
    body_buffer: DynamicBuffer,
    ring_buffer: DynamicBuffer,
    orbit_buffer: DynamicBuffer,
    sprite_buffer: DynamicBuffer,
    link_buffer: DynamicBuffer,

    size: [u32; 2],
    generation: u64,
    has_targets: bool,
    scene_texture: Option<wgpu::Texture>,
    scene_view: Option<wgpu::TextureView>,
    depth_view: Option<wgpu::TextureView>,
    bloom_a_texture: Option<wgpu::Texture>,
    bloom_a_view: Option<wgpu::TextureView>,
    bloom_b_texture: Option<wgpu::Texture>,
    bloom_b_view: Option<wgpu::TextureView>,
    bloom_c_texture: Option<wgpu::Texture>,
    bloom_c_view: Option<wgpu::TextureView>,
    bloom_d_texture: Option<wgpu::Texture>,
    bloom_d_view: Option<wgpu::TextureView>,
    output_texture: Option<wgpu::Texture>,
    output_view: Option<wgpu::TextureView>,
}

impl UniverseRenderer {
    pub fn new(device: &wgpu::Device, _queue: &wgpu::Queue) -> Self {
        // ---------- shader modules ----------
        let module = |label: &str, parts: &[&str]| -> wgpu::ShaderModule {
            let source = parts.concat();
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(Cow::Owned(source)),
            })
        };
        let sky_module = module("music-galaxy-sky", &[GLOBALS_WGSL, SKY_WGSL]);
        let star_module = module("music-galaxy-stars", &[GLOBALS_WGSL, STARS_WGSL]);
        let body_module = module("music-galaxy-bodies", &[GLOBALS_WGSL, BODIES_WGSL]);
        let ring_module = module("music-galaxy-rings", &[GLOBALS_WGSL, RINGS_WGSL]);
        let orbit_module = module("music-galaxy-orbits", &[GLOBALS_WGSL, ORBITS_WGSL]);
        let link_module = module("music-galaxy-links", &[GLOBALS_WGSL, LINKS_WGSL]);
        let sprite_module = module("music-galaxy-sprites", &[GLOBALS_WGSL, SPRITES_WGSL]);
        let post_module = module("music-galaxy-post", &[GLOBALS_WGSL, POST_WGSL]);

        // ---------- bind group layouts ----------
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("music-galaxy-globals-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(std::mem::size_of::<Globals>() as u64),
                },
                count: None,
            }],
        });
        let texture_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let post_texture_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("music-galaxy-post-texture-layout"),
                entries: &[
                    texture_entry(0),
                    texture_entry(1),
                    texture_entry(2),
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        let scene_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("music-galaxy-scene-pipeline-layout"),
                bind_group_layouts: &[&globals_layout],
                push_constant_ranges: &[],
            });
        let post_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("music-galaxy-post-pipeline-layout"),
            bind_group_layouts: &[&globals_layout, &post_texture_layout],
            push_constant_ranges: &[],
        });

        // ---------- globals + sampler ----------
        let globals_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("music-galaxy-globals"),
            contents: bytemuck::bytes_of(&Globals::default()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let globals_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("music-galaxy-globals-bind-group"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buffer.as_entire_binding(),
            }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("music-galaxy-linear-clamp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        // ---------- pipeline helpers ----------
        let additive = || wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let color_target = |format: wgpu::TextureFormat, blend: Option<wgpu::BlendState>| {
            Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })
        };
        let primitive = |topology: wgpu::PrimitiveTopology| wgpu::PrimitiveState {
            topology,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            unclipped_depth: false,
            polygon_mode: wgpu::PolygonMode::Fill,
            conservative: false,
        };
        let depth_state = |write: bool, compare: wgpu::CompareFunction| {
            Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: write,
                depth_compare: compare,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            })
        };

        // ---------- vertex layouts ----------
        const STAR_ATTRS: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32, 2 => Float32, 3 => Float32, 4 => Float32, 5 => Float32];
        let star_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<StarInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &STAR_ATTRS,
        };
        const SPHERE_ATTRS: [wgpu::VertexAttribute; 2] =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
        let sphere_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<SphereVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &SPHERE_ATTRS,
        };
        const BODY_ATTRS: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
            2 => Float32x3, 3 => Float32, 4 => Float32x3, 5 => Float32,
            6 => Float32, 7 => Float32, 8 => Float32, 9 => Float32
        ];
        let body_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<BodyInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &BODY_ATTRS,
        };
        const RING_ATTRS: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32, 2 => Float32, 3 => Float32,
            4 => Float32x3, 5 => Float32, 6 => Float32, 7 => Float32
        ];
        let ring_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<RingInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &RING_ATTRS,
        };
        const ORBIT_ATTRS: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32, 2 => Float32x3, 3 => Float32,
            4 => Float32x3, 5 => Float32, 6 => Float32x3, 7 => Float32
        ];
        let orbit_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<OrbitInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ORBIT_ATTRS,
        };
        const LINK_ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32, 2 => Float32x3, 3 => Float32
        ];
        let link_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<LinkVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &LINK_ATTRS,
        };
        const SPRITE_ATTRS: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32, 2 => Float32x4, 3 => Float32,
            4 => Float32, 5 => Float32, 6 => Float32
        ];
        let sprite_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<SpriteInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &SPRITE_ATTRS,
        };

        // ---------- scene pipelines ----------
        let sky_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("music-galaxy-sky-pipeline"),
            layout: Some(&scene_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &sky_module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: primitive(wgpu::PrimitiveTopology::TriangleList),
            depth_stencil: depth_state(false, wgpu::CompareFunction::Always),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &sky_module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[color_target(SCENE_FORMAT, None)],
            }),
            multiview: None,
            cache: None,
        });
        let star_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("music-galaxy-star-pipeline"),
            layout: Some(&scene_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &star_module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: std::slice::from_ref(&star_layout),
            },
            primitive: primitive(wgpu::PrimitiveTopology::TriangleList),
            depth_stencil: depth_state(false, wgpu::CompareFunction::LessEqual),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &star_module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[color_target(SCENE_FORMAT, Some(additive()))],
            }),
            multiview: None,
            cache: None,
        });
        let body_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("music-galaxy-body-pipeline"),
            layout: Some(&scene_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &body_module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[sphere_layout.clone(), body_layout.clone()],
            },
            primitive: primitive(wgpu::PrimitiveTopology::TriangleList),
            depth_stencil: depth_state(true, wgpu::CompareFunction::Less),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &body_module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[color_target(SCENE_FORMAT, None)],
            }),
            multiview: None,
            cache: None,
        });
        let ring_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("music-galaxy-ring-pipeline"),
            layout: Some(&scene_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &ring_module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: std::slice::from_ref(&ring_layout),
            },
            primitive: primitive(wgpu::PrimitiveTopology::TriangleList),
            depth_stencil: depth_state(false, wgpu::CompareFunction::LessEqual),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &ring_module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[color_target(SCENE_FORMAT, Some(additive()))],
            }),
            multiview: None,
            cache: None,
        });
        let orbit_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("music-galaxy-orbit-pipeline"),
            layout: Some(&scene_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &orbit_module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: std::slice::from_ref(&orbit_layout),
            },
            primitive: primitive(wgpu::PrimitiveTopology::LineList),
            depth_stencil: depth_state(false, wgpu::CompareFunction::LessEqual),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &orbit_module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[color_target(SCENE_FORMAT, Some(additive()))],
            }),
            multiview: None,
            cache: None,
        });
        let link_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("music-galaxy-link-pipeline"),
            layout: Some(&scene_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &link_module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: std::slice::from_ref(&link_layout),
            },
            primitive: primitive(wgpu::PrimitiveTopology::LineList),
            depth_stencil: depth_state(false, wgpu::CompareFunction::LessEqual),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &link_module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[color_target(SCENE_FORMAT, Some(additive()))],
            }),
            multiview: None,
            cache: None,
        });
        let sprite_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("music-galaxy-sprite-pipeline"),
            layout: Some(&scene_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &sprite_module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: std::slice::from_ref(&sprite_layout),
            },
            primitive: primitive(wgpu::PrimitiveTopology::TriangleList),
            depth_stencil: depth_state(false, wgpu::CompareFunction::LessEqual),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &sprite_module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[color_target(SCENE_FORMAT, Some(additive()))],
            }),
            multiview: None,
            cache: None,
        });

        // ---------- post pipelines ----------
        let make_post_pipeline = |label: &'static str,
                                  entry: &'static str,
                                  format: wgpu::TextureFormat|
         -> wgpu::RenderPipeline {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&post_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &post_module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: primitive(wgpu::PrimitiveTopology::TriangleList),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &post_module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[color_target(format, None)],
                }),
                multiview: None,
                cache: None,
            })
        };
        let bright_pipeline = make_post_pipeline("music-galaxy-bright", "fs_bright", SCENE_FORMAT);
        let down_pipeline = make_post_pipeline("music-galaxy-down", "fs_down", SCENE_FORMAT);
        let blur_h_pipeline = make_post_pipeline("music-galaxy-blur-h", "fs_blur_h", SCENE_FORMAT);
        let blur_v_pipeline = make_post_pipeline("music-galaxy-blur-v", "fs_blur_v", SCENE_FORMAT);
        let composite_pipeline =
            make_post_pipeline("music-galaxy-composite", "fs_composite", OUTPUT_FORMAT);

        // ---------- static star field ----------
        let stars = starfield(STAR_COUNT, 0x4D47_5354_4152_3031);
        let star_instances: Vec<StarInstance> = stars
            .into_iter()
            .map(|s| StarInstance {
                position: s.position,
                magnitude: s.magnitude,
                temperature: s.temperature,
                phase: s.phase,
                tint: s.tint,
                kind: s.kind,
            })
            .collect();
        let star_count = star_instances.len() as u32;
        let star_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("music-galaxy-stars"),
            contents: bytemuck::cast_slice(&star_instances),
            usage: wgpu::BufferUsages::VERTEX,
        });

        // ---------- unit sphere mesh ----------
        let (vertices, indices) = build_uv_sphere(18, 28);
        let sphere_index_count = indices.len() as u32;
        let sphere_vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("music-galaxy-sphere-vertices"),
            contents: bytemuck::cast_slice(&vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let sphere_index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("music-galaxy-sphere-indices"),
            contents: bytemuck::cast_slice(&indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        // ---------- dynamic buffers (initial capacities; grown on demand) ----------
        let body_buffer =
            DynamicBuffer::new_typed::<BodyInstance>(device, "music-galaxy-bodies", 2048);
        let ring_buffer =
            DynamicBuffer::new_typed::<RingInstance>(device, "music-galaxy-rings", 256);
        let orbit_buffer =
            DynamicBuffer::new_typed::<OrbitInstance>(device, "music-galaxy-orbits", 4096);
        let sprite_buffer =
            DynamicBuffer::new_typed::<SpriteInstance>(device, "music-galaxy-sprites", 32768);
        let link_buffer =
            DynamicBuffer::new_typed::<LinkVertex>(device, "music-galaxy-links", 8192);

        Self {
            post_texture_layout,
            globals_buffer,
            globals_bind_group,
            sampler,
            sky_pipeline,
            star_pipeline,
            body_pipeline,
            ring_pipeline,
            orbit_pipeline,
            link_pipeline,
            sprite_pipeline,
            bright_pipeline,
            down_pipeline,
            blur_h_pipeline,
            blur_v_pipeline,
            composite_pipeline,
            star_buffer,
            star_count,
            sphere_vertex_buffer,
            sphere_index_buffer,
            sphere_index_count,
            nebulae: Vec::new(),
            dust: Vec::new(),
            bodies: Vec::new(),
            rings: Vec::new(),
            orbits: Vec::new(),
            sprites: Vec::new(),
            links: Vec::new(),
            body_buffer,
            ring_buffer,
            orbit_buffer,
            sprite_buffer,
            link_buffer,
            size: [0, 0],
            generation: 0,
            has_targets: false,
            scene_texture: None,
            scene_view: None,
            depth_view: None,
            bloom_a_texture: None,
            bloom_a_view: None,
            bloom_b_texture: None,
            bloom_b_view: None,
            bloom_c_texture: None,
            bloom_c_view: None,
            bloom_d_texture: None,
            bloom_d_view: None,
            output_texture: None,
            output_view: None,
        }
    }

    /// Rebuild generated scene data after the layout changes (new library,
    /// layout style, spacing, era, colour mode, etc.).
    pub fn prepare_scene(&mut self, layout: &UniverseLayout) {
        self.nebulae = galaxy_nebulae(layout);
        self.dust = galaxy_dust(layout, DUST_PER_GALAXY);
    }

    pub fn output_view(&self) -> Option<&wgpu::TextureView> {
        self.output_view.as_ref()
    }

    pub fn output_generation(&self) -> u64 {
        self.generation
    }

    pub fn output_size(&self) -> [u32; 2] {
        self.size
    }

    pub fn nebula_count(&self) -> usize {
        self.nebulae.len()
    }

    pub fn dust_count(&self) -> usize {
        self.dust.len()
    }

    pub fn star_count(&self) -> usize {
        self.star_count as usize
    }

    fn ensure_targets(&mut self, device: &wgpu::Device, requested: [u32; 2]) {
        let width = requested[0].clamp(64, 3840);
        let height = requested[1].clamp(64, 2160);
        let size = [width, height];
        if self.has_targets && self.size == size {
            return;
        }
        let make_tex = |label: &str, w: u32, h: u32, format: wgpu::TextureFormat, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let hw = (width / 2).max(1);
        let hh = (height / 2).max(1);
        let qw = (width / 4).max(1);
        let qh = (height / 4).max(1);
        let rt = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let out_usage = rt | wgpu::TextureUsages::COPY_SRC;

        let scene = make_tex("music-galaxy-scene", width, height, SCENE_FORMAT, rt);
        let scene_view = scene.create_view(&wgpu::TextureViewDescriptor::default());
        let depth = make_tex(
            "music-galaxy-depth",
            width,
            height,
            DEPTH_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());
        let bloom_a = make_tex("music-galaxy-bloom-a", hw, hh, SCENE_FORMAT, rt);
        let bloom_a_view = bloom_a.create_view(&wgpu::TextureViewDescriptor::default());
        let bloom_b = make_tex("music-galaxy-bloom-b", hw, hh, SCENE_FORMAT, rt);
        let bloom_b_view = bloom_b.create_view(&wgpu::TextureViewDescriptor::default());
        let bloom_c = make_tex("music-galaxy-bloom-c", qw, qh, SCENE_FORMAT, rt);
        let bloom_c_view = bloom_c.create_view(&wgpu::TextureViewDescriptor::default());
        let bloom_d = make_tex("music-galaxy-bloom-d", qw, qh, SCENE_FORMAT, rt);
        let bloom_d_view = bloom_d.create_view(&wgpu::TextureViewDescriptor::default());
        let output = make_tex(
            "music-galaxy-output",
            width,
            height,
            OUTPUT_FORMAT,
            out_usage,
        );
        let output_view = output.create_view(&wgpu::TextureViewDescriptor::default());

        self.scene_texture = Some(scene);
        self.scene_view = Some(scene_view);
        self.depth_view = Some(depth_view);
        self.bloom_a_texture = Some(bloom_a);
        self.bloom_a_view = Some(bloom_a_view);
        self.bloom_b_texture = Some(bloom_b);
        self.bloom_b_view = Some(bloom_b_view);
        self.bloom_c_texture = Some(bloom_c);
        self.bloom_c_view = Some(bloom_c_view);
        self.bloom_d_texture = Some(bloom_d);
        self.bloom_d_view = Some(bloom_d_view);
        self.output_texture = Some(output);
        self.output_view = Some(output_view);
        self.size = size;
        self.has_targets = true;
        self.generation = self.generation.wrapping_add(1);
    }

    fn build_frame(&mut self, input: &SceneInput) -> Globals {
        let layout = input.layout;
        let settings = input.settings;
        let cam = input.camera;
        let audio = input.audio;
        let width = self.size[0] as f32;
        let height = self.size[1] as f32;
        let viewport = (width, height);
        let focal = 0.5 * height / (cam.fov_y * 0.5).tan();
        let ui_px = (height / 900.0).clamp(0.7, 2.2);
        let time = input.time;
        let eye = cam.eye;
        let forward = cam.forward;
        let reactivity = settings.reactivity.clamp(0.0, 1.5);
        let beat = audio.beat * reactivity;
        let bass = audio.bass * reactivity;
        let treble = audio.treble * reactivity;

        let pal = palette(settings.palette);
        let accent = srgb_to_linear(pal.accent);
        let ion = srgb_to_linear(pal.ion);
        let violet = srgb_to_linear(pal.violet);
        let space_tint = srgb_to_linear(pal.space_tint);
        let sun = [1.0f32, 0.92, 0.80];

        let globals = Globals {
            view_proj: cam.view_proj.to_cols_array_2d(),
            inv_view_proj: cam.inv_view_proj.to_cols_array_2d(),
            cam_pos: [eye.x, eye.y, eye.z, 1.0],
            cam_right: [cam.right.x, cam.right.y, cam.right.z, 0.0],
            cam_up: [cam.up.x, cam.up.y, cam.up.z, 0.0],
            cam_fwd: [forward.x, forward.y, forward.z, 0.0],
            resolution: [width, height, time, focal],
            timing: [cam.aspect, 0.0, time, 0.0],
            param_a: [
                reactivity,
                settings.glow.clamp(0.2, 2.0),
                settings.bloom.clamp(0.0, 2.0) * 0.92,
                1.05,
            ],
            param_b: [
                settings.star_density.clamp(0.25, 1.5),
                settings.nebula.clamp(0.0, 1.5),
                if settings.grain { 1.0 } else { 0.0 },
                if settings.orbits { 1.0 } else { 0.0 },
            ],
            param_c: [0.0; 4],
            audio_a: [
                audio.bass.clamp(0.0, 1.5),
                audio.mid.clamp(0.0, 1.5),
                audio.treble.clamp(0.0, 1.5),
                audio.beat.clamp(0.0, 1.5),
            ],
            audio_b: [
                audio.rms.clamp(0.0, 1.5),
                audio.onset.clamp(0.0, 1.5),
                reactivity,
                0.0,
            ],
            accent: [accent[0], accent[1], accent[2], 1.0],
            ion: [ion[0], ion[1], ion[2], 1.0],
            violet: [violet[0], violet[1], violet[2], 1.0],
            space_tint: [space_tint[0], space_tint[1], space_tint[2], 1.0],
            spectrum: {
                let mut s = [[0.0f32; 4]; 8];
                for i in 0..32 {
                    s[i / 4][i % 4] = audio.bands[i].clamp(0.0, 1.5);
                }
                s
            },
        };

        self.bodies.clear();
        self.rings.clear();
        self.orbits.clear();
        self.sprites.clear();
        self.links.clear();

        let positions = layout.positions_at(time);
        let nodes = &layout.nodes;

        // Which artist systems are on screen? Used to cull orbit batches.
        let mut artist_screen: Vec<Option<f32>> = vec![None; nodes.len()];
        for (i, node) in nodes.iter().enumerate() {
            if node.kind != NodeKind::Artist {
                continue;
            }
            let pos = positions[i];
            let depth = (pos - eye).dot(forward);
            if depth <= 0.12 {
                continue;
            }
            let margin = cam.angular_size_px(node.radius, depth, height) + 48.0 * ui_px;
            if let Some((_p, _d)) = project_in_view(&cam, pos, viewport, margin) {
                artist_screen[i] = Some(depth);
            }
        }
        // Highlight the selected/hovered object, plus the planet orbit that owns
        // the selected track.
        let focus_idx = input.selected.or(input.hovered);
        let selected_album_anchor: Option<usize> = focus_idx.and_then(|idx| {
            let n = nodes.get(idx)?;
            match n.kind {
                NodeKind::Album => Some(idx),
                NodeKind::Track => n.parent,
                _ => None,
            }
        });

        // ---------- opaque bodies + per-node glows ----------
        for (i, node) in nodes.iter().enumerate() {
            let pos = positions[i];
            let depth = (pos - eye).dot(forward);
            if depth <= 0.12 {
                continue;
            }
            let is_hovered = input.hovered == Some(i);
            match node.kind {
                NodeKind::Galaxy => {
                    // Galaxy core glow + gentle flare.
                    let core_px = cam.angular_size_px(node.radius, depth, height);
                    if project_in_view(&cam, pos, viewport, core_px + 140.0 * ui_px).is_none() {
                        continue;
                    }
                    let dist = eye.distance(pos);
                    let inside = 1.0 - (dist / (node.radius * 1.45)).clamp(0.0, 1.0);
                    let fade = 1.0 - 0.62 * inside;
                    let halo = (node.radius * 0.50).max(7.0 * ui_px * depth / focal);
                    let halo_a = (0.15 + 0.10 * node.brightness) * fade * (1.0 + 0.12 * bass);
                    self.sprites.push(SpriteInstance {
                        center: pos.to_array(),
                        size: halo,
                        color: [node.color[0], node.color[1], node.color[2], halo_a.min(0.8)],
                        kind: 0.0,
                        seed: node.seed,
                        aux: 0.0,
                        pad: 0.0,
                    });
                    let flare = (node.radius * 0.21).max(5.0 * ui_px * depth / focal);
                    let warm = mix3(node.color, sun, 0.38);
                    let flare_a = (0.24 + 0.16 * node.brightness) * fade;
                    self.sprites.push(SpriteInstance {
                        center: pos.to_array(),
                        size: flare,
                        color: [warm[0], warm[1], warm[2], flare_a.min(0.85)],
                        kind: 4.0,
                        seed: node.seed + 0.31,
                        aux: 0.0,
                        pad: 0.0,
                    });
                }
                NodeKind::Artist => {
                    let star_core = 0.30 + 0.32 * node.brightness;
                    let core_px = cam.angular_size_px(star_core, depth, height);
                    if project_in_view(&cam, pos, viewport, 52.0 * ui_px).is_none() {
                        continue;
                    }
                    if core_px >= 0.48 {
                        self.bodies.push(BodyInstance {
                            center: pos.to_array(),
                            radius: star_core,
                            color: node.color,
                            emission: 0.80 + 0.55 * node.brightness,
                            seed: node.seed,
                            style: 2.0,
                            brightness: node.brightness,
                            pad: 0.0,
                        });
                    }
                    let close_boost = if depth < 44.0 { star_core * 1.22 } else { 0.0 };
                    let halo_px = (4.6
                        + 8.6 * node.brightness
                        + if is_hovered { 2.5 } else { 0.0 }
                        + 1.8 * beat)
                        * ui_px;
                    let halo_world = (halo_px * depth / focal).max(close_boost);
                    let halo_a = (0.22 + 0.20 * node.brightness + 0.10 * beat).min(0.68);
                    self.sprites.push(SpriteInstance {
                        center: pos.to_array(),
                        size: halo_world,
                        color: [node.color[0], node.color[1], node.color[2], halo_a],
                        kind: 0.0,
                        seed: node.seed,
                        aux: 0.0,
                        pad: 0.0,
                    });
                    let flare_px = (halo_px * 1.45 + 2.0 * ui_px) * (1.0 + 0.10 * treble);
                    let flare_world = (flare_px * depth / focal).max(if depth < 44.0 {
                        star_core * 1.55
                    } else {
                        0.0
                    });
                    let flare_color = mix3(node.color, sun, 0.30);
                    let flare_a = (0.16 + 0.18 * node.brightness + 0.10 * treble).min(0.62);
                    self.sprites.push(SpriteInstance {
                        center: pos.to_array(),
                        size: flare_world,
                        color: [flare_color[0], flare_color[1], flare_color[2], flare_a],
                        kind: 4.0,
                        seed: node.seed + 0.53,
                        aux: 0.0,
                        pad: 0.0,
                    });
                }
                NodeKind::Album => {
                    let px = cam.angular_size_px(node.radius, depth, height);
                    if px < 1.75 {
                        continue;
                    }
                    if project_in_view(&cam, pos, viewport, px * 2.2 + 16.0).is_none() {
                        continue;
                    }
                    self.bodies.push(BodyInstance {
                        center: pos.to_array(),
                        radius: node.radius,
                        color: node.color,
                        emission: 0.0,
                        seed: node.seed,
                        style: 0.0,
                        brightness: node.brightness,
                        pad: 0.0,
                    });
                    if px >= 3.6 {
                        if let Some(ring) = planet_ring(node) {
                            push_ring(&mut self.rings, pos, node.radius, &ring, node.brightness);
                        }
                    }
                }
                NodeKind::Track => {
                    let px = cam.angular_size_px(node.radius, depth, height);
                    if px < 0.85 {
                        continue;
                    }
                    if project_in_view(&cam, pos, viewport, px * 2.4 + 12.0).is_none() {
                        continue;
                    }
                    self.bodies.push(BodyInstance {
                        center: pos.to_array(),
                        radius: node.radius,
                        color: node.color,
                        emission: 0.0,
                        seed: node.seed,
                        style: 1.0,
                        brightness: node.brightness,
                        pad: 0.0,
                    });
                }
            }
        }

        // ---------- orbit lines ----------
        if settings.orbits {
            // Planet orbits around artist systems.
            for (i, node) in nodes.iter().enumerate() {
                if node.kind != NodeKind::Album {
                    continue;
                }
                let Some(parent) = node.parent else { continue };
                let Some(a_depth) = artist_screen.get(parent).and_then(|x| *x) else {
                    continue;
                };
                let Some(orbit) = &node.orbit else { continue };
                let dist_eye = eye.distance(positions[parent]);
                if dist_eye > 140.0 * settings.spacing.max(0.75) {
                    continue;
                }
                let orbit_px = cam.angular_size_px(orbit.radius, a_depth, height);
                if orbit_px < 4.5 * ui_px {
                    continue;
                }
                let highlight = focus_idx == Some(i) || selected_album_anchor == Some(i);
                let (color, alpha, dash) = if highlight {
                    (mix3(node.color, accent, 0.55), 0.86, 1.0)
                } else {
                    (
                        node.color,
                        (0.13 + 0.13 * node.brightness).clamp(0.09, 0.32),
                        0.0,
                    )
                };
                self.orbits.push(OrbitInstance {
                    center: positions[parent].to_array(),
                    radius: orbit.radius,
                    color,
                    alpha,
                    axis_u: orbit.axis_u.to_array(),
                    dash,
                    axis_v: orbit.axis_v.to_array(),
                    phase: orbit.phase,
                });
            }
            // Moon orbits around album planets (only when close enough to read).
            for (i, node) in nodes.iter().enumerate() {
                if node.kind != NodeKind::Track {
                    continue;
                }
                let Some(album_idx) = node.parent else {
                    continue;
                };
                let Some(album) = nodes.get(album_idx) else {
                    continue;
                };
                let Some(artist_idx) = album.parent else {
                    continue;
                };
                let Some(a_depth) = artist_screen.get(artist_idx).and_then(|x| *x) else {
                    continue;
                };
                let Some(orbit) = &node.orbit else { continue };
                let highlight = focus_idx == Some(i) || selected_album_anchor == Some(album_idx);
                let album_dist = eye.distance(positions[album_idx]);
                let max_dist = if highlight { 72.0 } else { 36.0 };
                if album_dist > max_dist {
                    continue;
                }
                let orbit_px = cam.angular_size_px(orbit.radius, a_depth, height);
                if orbit_px < 5.0 * ui_px {
                    continue;
                }
                let (color, alpha, dash) = if highlight {
                    (mix3(node.color, accent, 0.55), 0.82, 1.0)
                } else {
                    (
                        node.color,
                        (0.10 + 0.10 * node.brightness).clamp(0.07, 0.24),
                        0.0,
                    )
                };
                self.orbits.push(OrbitInstance {
                    center: positions[album_idx].to_array(),
                    radius: orbit.radius,
                    color,
                    alpha,
                    axis_u: orbit.axis_u.to_array(),
                    dash,
                    axis_v: orbit.axis_v.to_array(),
                    phase: orbit.phase,
                });
            }
        }

        // ---------- nebulae ----------
        if settings.nebula > 0.01 && !self.nebulae.is_empty() {
            let per = galaxy_generator::NEBULA_PUFFS_PER_GALAXY;
            let mut galaxy_ordinal = 0usize;
            for galaxy in nodes.iter() {
                if galaxy.kind != NodeKind::Galaxy {
                    continue;
                }
                // Generator output follows `layout.galaxies()` order.
                let ordinal = galaxy_ordinal;
                galaxy_ordinal += 1;
                let start = ordinal * per;
                if start + per > self.nebulae.len() {
                    continue;
                }
                let brightness = galaxy.brightness.clamp(0.2, 1.05);
                let alpha = (0.21 * settings.nebula * (0.58 + 0.42 * brightness)).clamp(0.0, 0.75);
                for puff in &self.nebulae[start..start + per] {
                    // Fade puffs the camera is inside or right next to, so flying
                    // through a system never fills the screen with flat fog.
                    let dist = eye.distance(Vec3::from_array(puff.position));
                    let near_fade = smoothstep(puff.size * 0.60, puff.size * 1.65, dist);
                    let a = alpha * near_fade;
                    if a < 0.004 {
                        continue;
                    }
                    self.sprites.push(SpriteInstance {
                        center: puff.position,
                        size: puff.size * 0.72,
                        color: [puff.color[0], puff.color[1], puff.color[2], a],
                        kind: 1.0,
                        seed: puff.seed,
                        aux: puff.kind,
                        pad: 0.0,
                    });
                }
            }
        }

        // ---------- galaxy dust ----------
        for dust in &self.dust {
            self.sprites.push(SpriteInstance {
                center: dust.position,
                size: dust.size * 0.78,
                color: [dust.color[0], dust.color[1], dust.color[2], 0.52],
                kind: 3.0,
                seed: dust.phase,
                aux: dust.kind,
                pad: 0.0,
            });
        }

        // ---------- selection / hover rings ----------
        let ring_specs = [(input.selected, true), (input.hovered, false)];
        for (maybe_idx, is_selected) in ring_specs {
            let Some(idx) = maybe_idx else { continue };
            if idx >= nodes.len() {
                continue;
            }
            if !is_selected && input.hovered == input.selected {
                continue;
            }
            let node = &nodes[idx];
            let pos = positions[idx];
            let depth = (pos - eye).dot(forward);
            if depth <= 0.12 {
                continue;
            }
            let ring_radius_world = match node.kind {
                NodeKind::Galaxy => node.radius * 1.04,
                NodeKind::Artist => node.radius * 0.84,
                NodeKind::Album => (node.radius * 1.9).max(15.0 * ui_px * depth / focal),
                NodeKind::Track => (node.radius * 2.7).max(11.0 * ui_px * depth / focal),
            };
            // The ring shader draws its main circle at 0.86 of the quad extent.
            let quad_half = ring_radius_world / 0.86;
            let color = if is_selected {
                mix3(node.color, accent, 0.65)
            } else {
                mix3(node.color, [1.0, 1.0, 1.0], 0.35)
            };
            let alpha = if is_selected { 0.86 } else { 0.30 };
            self.sprites.push(SpriteInstance {
                center: pos.to_array(),
                size: quad_half,
                color: [color[0], color[1], color[2], alpha],
                kind: 2.0,
                seed: node.seed,
                aux: 0.0,
                pad: 0.0,
            });
            if is_selected {
                self.sprites.push(SpriteInstance {
                    center: pos.to_array(),
                    size: quad_half * 1.14,
                    color: [color[0], color[1], color[2], alpha * 0.10],
                    kind: 2.0,
                    seed: node.seed + 0.37,
                    aux: 1.0,
                    pad: 0.0,
                });
            }
        }

        // ---------- constellation links ----------
        for line in input.constellation_lines {
            let mut color = line.color;
            // The app supplies display-referred RGB; lift it into a glow-friendly range.
            color = [color[0] * 1.15, color[1] * 1.15, color[2] * 1.15];
            self.links.push(LinkVertex {
                position: line.a.to_array(),
                alpha: 0.88,
                color,
                pad: 0.0,
            });
            self.links.push(LinkVertex {
                position: line.b.to_array(),
                alpha: 0.88,
                color,
                pad: 0.0,
            });
            // Small star-chart nodes at segment starts.
            let depth = (line.a - eye).dot(forward);
            if depth > 0.5 {
                let size = (4.8 * ui_px * depth / focal).max(0.08);
                self.sprites.push(SpriteInstance {
                    center: line.a.to_array(),
                    size,
                    color: [color[0], color[1], color[2], 0.34],
                    kind: 0.0,
                    seed: 0.0,
                    aux: 0.0,
                    pad: 0.0,
                });
            }
        }

        globals
    }

    /// Render one complete frame into the internal HDR scene + bloom chain and
    /// composite into the registered sRGB output texture.
    pub fn render_to_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        input: &SceneInput,
    ) {
        self.ensure_targets(device, input.target_size);
        let globals = self.build_frame(input);
        queue.write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));
        self.body_buffer.upload(device, queue, &self.bodies);
        self.ring_buffer.upload(device, queue, &self.rings);
        self.orbit_buffer.upload(device, queue, &self.orbits);
        self.sprite_buffer.upload(device, queue, &self.sprites);
        self.link_buffer.upload(device, queue, &self.links);

        let scene_view = self.scene_view.as_ref().expect("targets exist");
        let depth_view = self.depth_view.as_ref().expect("targets exist");
        let output_view = self.output_view.as_ref().expect("targets exist");
        let bloom_a_view = self.bloom_a_view.as_ref().expect("targets exist");
        let bloom_b_view = self.bloom_b_view.as_ref().expect("targets exist");
        let bloom_c_view = self.bloom_c_view.as_ref().expect("targets exist");
        let bloom_d_view = self.bloom_d_view.as_ref().expect("targets exist");

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("music-galaxy-frame-encoder"),
        });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("music-galaxy-scene-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: scene_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.002,
                            g: 0.003,
                            b: 0.008,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_bind_group(0, &self.globals_bind_group, &[]);

            // Sky
            pass.set_pipeline(&self.sky_pipeline);
            pass.draw(0..3, 0..1);

            // Opaque bodies
            if !self.bodies.is_empty() {
                pass.set_pipeline(&self.body_pipeline);
                pass.set_vertex_buffer(0, self.sphere_vertex_buffer.slice(..));
                pass.set_vertex_buffer(1, self.body_buffer.buffer.slice(..));
                pass.set_index_buffer(
                    self.sphere_index_buffer.slice(..),
                    wgpu::IndexFormat::Uint32,
                );
                pass.draw_indexed(0..self.sphere_index_count, 0, 0..self.bodies.len() as u32);
            }

            // Rings
            if !self.rings.is_empty() {
                pass.set_pipeline(&self.ring_pipeline);
                pass.set_vertex_buffer(0, self.ring_buffer.buffer.slice(..));
                pass.draw(0..RING_SEGMENTS * 6, 0..self.rings.len() as u32);
            }

            // Orbit outlines
            if !self.orbits.is_empty() {
                pass.set_pipeline(&self.orbit_pipeline);
                pass.set_vertex_buffer(0, self.orbit_buffer.buffer.slice(..));
                pass.draw(0..ORBIT_SEGMENTS * 2, 0..self.orbits.len() as u32);
            }

            // Constellation links
            if !self.links.is_empty() {
                pass.set_pipeline(&self.link_pipeline);
                pass.set_vertex_buffer(0, self.link_buffer.buffer.slice(..));
                pass.draw(0..self.links.len() as u32, 0..1);
            }

            // Background star field (one instanced draw call for 210k stars)
            pass.set_pipeline(&self.star_pipeline);
            pass.set_vertex_buffer(0, self.star_buffer.slice(..));
            pass.draw(0..6, 0..self.star_count);

            // Additive glows, nebulae, dust and selection rings
            if !self.sprites.is_empty() {
                pass.set_pipeline(&self.sprite_pipeline);
                pass.set_vertex_buffer(0, self.sprite_buffer.buffer.slice(..));
                pass.draw(0..6, 0..self.sprites.len() as u32);
            }
        }

        // ---- post chain ----
        let post_layout = &self.post_texture_layout;
        let globals_bg = &self.globals_bind_group;
        let sampler = &self.sampler;
        draw_post_pass(
            device,
            &mut encoder,
            "music-galaxy-bright",
            &self.bright_pipeline,
            post_layout,
            globals_bg,
            sampler,
            scene_view,
            scene_view,
            scene_view,
            bloom_a_view,
        );
        draw_post_pass(
            device,
            &mut encoder,
            "music-galaxy-blur-h-half",
            &self.blur_h_pipeline,
            post_layout,
            globals_bg,
            sampler,
            bloom_a_view,
            bloom_a_view,
            bloom_a_view,
            bloom_b_view,
        );
        draw_post_pass(
            device,
            &mut encoder,
            "music-galaxy-blur-v-half",
            &self.blur_v_pipeline,
            post_layout,
            globals_bg,
            sampler,
            bloom_b_view,
            bloom_b_view,
            bloom_b_view,
            bloom_a_view,
        );
        draw_post_pass(
            device,
            &mut encoder,
            "music-galaxy-down",
            &self.down_pipeline,
            post_layout,
            globals_bg,
            sampler,
            bloom_a_view,
            bloom_a_view,
            bloom_a_view,
            bloom_c_view,
        );
        draw_post_pass(
            device,
            &mut encoder,
            "music-galaxy-blur-h-quarter",
            &self.blur_h_pipeline,
            post_layout,
            globals_bg,
            sampler,
            bloom_c_view,
            bloom_c_view,
            bloom_c_view,
            bloom_d_view,
        );
        draw_post_pass(
            device,
            &mut encoder,
            "music-galaxy-blur-v-quarter",
            &self.blur_v_pipeline,
            post_layout,
            globals_bg,
            sampler,
            bloom_d_view,
            bloom_d_view,
            bloom_d_view,
            bloom_c_view,
        );
        draw_post_pass(
            device,
            &mut encoder,
            "music-galaxy-composite",
            &self.composite_pipeline,
            post_layout,
            globals_bg,
            sampler,
            scene_view,
            bloom_a_view,
            bloom_c_view,
            output_view,
        );

        queue.submit(Some(encoder.finish()));
    }

    /// Render one frame and save the composited output as a PNG. Used by the
    /// headless preview command and for visual verification.
    pub fn render_and_save_png(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        input: &SceneInput,
        path: &std::path::Path,
    ) -> Result<(), String> {
        self.render_to_texture(device, queue, input);
        let width = self.size[0];
        let height = self.size[1];
        let output = self
            .output_texture
            .as_ref()
            .ok_or_else(|| "output texture was not created".to_string())?;
        let row_bytes = width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = row_bytes.div_ceil(align) * align;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("music-galaxy-readback"),
            size: (padded as u64) * (height as u64),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("music-galaxy-readback-encoder"),
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: output,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));

        let (tx, rx) = mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = tx.send(result);
            });
        device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| format!("readback channel closed: {e}"))?
            .map_err(|e| format!("readback map failed: {e}"))?;

        let mapped = buffer.slice(..).get_mapped_range();
        let mut pixels = Vec::with_capacity((row_bytes * height) as usize);
        for row in 0..height {
            let start = (row * padded) as usize;
            pixels.extend_from_slice(&mapped[start..start + row_bytes as usize]);
        }
        drop(mapped);
        buffer.unmap();

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("could not create screenshot folder: {e}"))?;
            }
        }
        image::save_buffer(path, &pixels, width, height, image::ColorType::Rgba8)
            .map_err(|e| format!("could not write PNG: {e}"))
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_post_pass(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    pipeline: &wgpu::RenderPipeline,
    layout: &wgpu::BindGroupLayout,
    globals_bg: &wgpu::BindGroup,
    sampler: &wgpu::Sampler,
    t0: &wgpu::TextureView,
    t1: &wgpu::TextureView,
    t2: &wgpu::TextureView,
    output: &wgpu::TextureView,
) {
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(t0),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(t1),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(t2),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: output,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, globals_bg, &[]);
    pass.set_bind_group(1, &bind_group, &[]);
    pass.draw(0..3, 0..1);
}

fn project_in_view(
    cam: &CameraFrame,
    pos: Vec3,
    viewport: (f32, f32),
    margin_px: f32,
) -> Option<(Vec2, f32)> {
    let (p, depth) = cam.project(pos, viewport)?;
    if depth <= 0.12 {
        return None;
    }
    if p.x < -margin_px
        || p.x > viewport.0 + margin_px
        || p.y < -margin_px
        || p.y > viewport.1 + margin_px
    {
        return None;
    }
    Some((p, depth))
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn push_ring(
    rings: &mut Vec<RingInstance>,
    center: Vec3,
    radius: f32,
    ring: &PlanetRing,
    brightness: f32,
) {
    rings.push(RingInstance {
        center: center.to_array(),
        inner: radius * ring.inner_ratio,
        outer: radius * ring.outer_ratio,
        tilt: ring.tilt,
        color: [ring.color[0], ring.color[1], ring.color[2]],
        opacity: (ring.opacity * (0.72 + 0.25 * brightness)).clamp(0.2, 0.95),
        seed: ring.seed,
        pad: 0.0,
    });
}

/// Unit UV sphere used by every opaque body. Normals equal positions.
fn build_uv_sphere(lat_segments: u32, lon_segments: u32) -> (Vec<SphereVertex>, Vec<u32>) {
    let lat = lat_segments.max(3);
    let lon = lon_segments.max(4);
    let mut vertices = Vec::with_capacity(((lat + 1) * (lon + 1)) as usize);
    for y in 0..=lat {
        let v = y as f32 / lat as f32;
        let theta = v * std::f32::consts::PI;
        let (sin_t, cos_t) = theta.sin_cos();
        for x in 0..=lon {
            let u = x as f32 / lon as f32;
            let phi = u * TAU;
            let (sin_p, cos_p) = phi.sin_cos();
            let p = [sin_t * cos_p, cos_t, sin_t * sin_p];
            vertices.push(SphereVertex {
                position: p,
                normal: p,
            });
        }
    }
    let mut indices = Vec::with_capacity((lat * lon * 6) as usize);
    let ring = lon + 1;
    for y in 0..lat {
        for x in 0..lon {
            let a = y * ring + x;
            let b = a + ring;
            let c = a + 1;
            let d = b + 1;
            indices.extend_from_slice(&[a, b, c, c, b, d]);
        }
    }
    (vertices, indices)
}

/// Re-exported so the app can build preview scenes without depending on the
/// generator crate directly.
pub fn surface_is_star(seed: f32) -> bool {
    surface_params(seed, false, false).style == SurfaceStyle::Star
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sphere_mesh_has_expected_topology() {
        let (verts, indices) = build_uv_sphere(18, 28);
        assert_eq!(verts.len(), 19 * 29);
        assert_eq!(indices.len(), 18 * 28 * 6);
        assert!(indices.iter().all(|i| (*i as usize) < verts.len()));
        for v in &verts {
            let len = Vec3::from_array(v.position).length();
            assert!((len - 1.0).abs() < 1e-4);
            assert_eq!(v.position, v.normal);
        }
    }

    #[test]
    fn shader_sources_compile_as_non_empty() {
        for src in [
            GLOBALS_WGSL,
            SKY_WGSL,
            STARS_WGSL,
            BODIES_WGSL,
            RINGS_WGSL,
            ORBITS_WGSL,
            LINKS_WGSL,
            SPRITES_WGSL,
            POST_WGSL,
        ] {
            assert!(src.len() > 200);
        }
    }
}
