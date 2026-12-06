// Draws a zone with the game's own material programs, and the sky behind it.
//
// Group 0 holds what is the same for every part: the frame's constants, two samplers and the
// engine's textures. Group 1 is one part's material: its constants and its textures.

use crate::camera::{Camera, Frustum};
use crate::job::{Job, Step};
use crate::xiv::dxt;
use crate::xiv::model::{Packing, Surface};
use crate::xiv::shader::{frame_len, frame_slot};
use crate::xiv::texture::Format;
use crate::xiv::weather::Light;
use crate::zone::{Image, Zone};
use eframe::egui_wgpu::wgpu;
use glam::{Mat4, Vec3};
use std::collections::HashMap;
use std::future::Future;
use wgpu::util::DeviceExt;

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const ENV_SIDE: u32 = 16;
const ROW_BYTES: u64 = std::mem::size_of::<[[f32; 4]; 3]>() as u64;

struct Part {
    pipeline: usize,
    group: wgpu::BindGroup,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    placements: usize,
}

// A zone ready to draw.
pub struct Scene {
    pipelines: Vec<Option<wgpu::RenderPipeline>>,
    // Per model, the matrix rows of every place it stands and the sphere around each.
    placements: Vec<Vec<[[f32; 4]; 3]>>,
    spheres: Vec<Vec<[f32; 4]>>,
    // The rows of the places the camera sees, each model's run where `shown` says.
    rows: wgpu::Buffer,
    shown: Vec<(u32, u32)>,
    scratch: Vec<[[f32; 4]; 3]>,
    parts: Vec<Part>,
    // The frame group and sky with the zone's own environment map, when it has one.
    frame: Option<wgpu::BindGroup>,
    sky: Option<wgpu::BindGroup>,
    pub light: Light,
    pub skipped: usize,
}

// What every zone shares. Cheap to clone, so the loader thread can build with it.
#[derive(Clone)]
pub struct Kit {
    frame: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    group: wgpu::BindGroup,
    tiled: wgpu::Sampler,
    clamped: wgpu::Sampler,
    blank: wgpu::TextureView,
    grey: wgpu::TextureView,
    sky_buffer: wgpu::Buffer,
    sky_layout: wgpu::BindGroupLayout,
    sky_pipeline: wgpu::RenderPipeline,
    target: wgpu::TextureFormat,
    // Whether the GPU reads DXT blocks itself.
    compressed: bool,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SkyUniform {
    to_world: [[f32; 4]; 4],
    eye: [f32; 4],
    fog: [f32; 4],
    params: [f32; 4],
}

// The environment maps hold the sky dimmer than it looks; this brings it up to the brightness of
// the lit ground.
const SKY_GAIN: f32 = 2.0;

fn depth_state(surface: Surface) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: DEPTH,
        depth_write_enabled: Some(surface.depth_write),
        depth_compare: Some(wgpu::CompareFunction::LessEqual),
        stencil: wgpu::StencilState::default(),
        // Blended layers lie right on the ground they blend into. Pull them a little towards
        // the eye so the two don't flicker.
        bias: if surface.blends() {
            wgpu::DepthBiasState {
                constant: -2,
                slope_scale: -1.0,
                clamp: 0.0,
            }
        } else {
            wgpu::DepthBiasState::default()
        },
    }
}

fn texture_entry(binding: u32, cube: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: if cube {
                wgpu::TextureViewDimension::Cube
            } else {
                wgpu::TextureViewDimension::D2
            },
            multisampled: false,
        },
        count: None,
    }
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

// A small sky to stand in for the engine's environment maps: `up` overhead, `side` at the
// horizon, `down` underfoot.
fn sky(device: &wgpu::Device, queue: &wgpu::Queue, colors: [[f32; 3]; 3]) -> wgpu::TextureView {
    let [up, side, down] = colors.map(Vec3::from);
    let mut data = Vec::new();
    let levels = ENV_SIDE.ilog2() + 1;
    for level in 0..levels {
        let n = (ENV_SIDE >> level).max(1);
        for face in 0..6 {
            for y in 0..n {
                for x in 0..n {
                    let u = (x as f32 + 0.5) / n as f32 * 2.0 - 1.0;
                    let v = (y as f32 + 0.5) / n as f32 * 2.0 - 1.0;
                    let dir = match face {
                        0 => Vec3::new(1.0, -v, -u),
                        1 => Vec3::new(-1.0, -v, u),
                        2 => Vec3::new(u, 1.0, v),
                        3 => Vec3::new(u, -1.0, -v),
                        4 => Vec3::new(u, -v, 1.0),
                        _ => Vec3::new(-u, -v, -1.0),
                    }
                    .normalize();
                    let c = if dir.y >= 0.0 {
                        side.lerp(up, dir.y.sqrt())
                    } else {
                        side.lerp(down, (-dir.y).sqrt())
                    };
                    data.extend(c.to_array().map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8));
                    data.push(255);
                }
            }
        }
    }
    // Faces are stored one after another, each with all its levels.
    let mut by_face = Vec::with_capacity(data.len());
    for face in 0..6 {
        let mut at = 0;
        for level in 0..levels {
            let n = ((ENV_SIDE >> level).max(1) as usize).pow(2) * 4;
            by_face.extend_from_slice(&data[at + face * n..at + (face + 1) * n]);
            at += n * 6;
        }
    }
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("sky"),
            size: wgpu::Extent3d {
                width: ENV_SIDE,
                height: ENV_SIDE,
                depth_or_array_layers: 6,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &by_face,
    );
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    })
}

fn flat(device: &wgpu::Device, queue: &wgpu::Queue, color: [u8; 4]) -> wgpu::TextureView {
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("flat"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &color,
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

// Group 0. `views` are the environment map, which the programs both reflect and take light
// from, then the white and grey stand-ins for the engine's other textures.
fn frame_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    frame: &wgpu::Buffer,
    [tiled, clamped]: [&wgpu::Sampler; 2],
    [env, white, grey]: [&wgpu::TextureView; 3],
) -> wgpu::BindGroup {
    let view = wgpu::BindingResource::TextureView;
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("zone frame"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: frame.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(tiled),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(clamped),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: view(env),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: view(env),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: view(white),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: view(grey),
            },
        ],
    })
}

// All the placements' rows in one buffer, and where each model's run starts and how long it is.
fn upload_rows(
    device: &wgpu::Device,
    placements: &[Vec<[[f32; 4]; 3]>],
) -> (wgpu::Buffer, Vec<(u32, u32)>) {
    let mut start = 0;
    let shown = placements
        .iter()
        .map(|rows| {
            let run = (start, rows.len() as u32);
            start += run.1;
            run
        })
        .collect();
    let all = placements.concat();
    let rows = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("zone placements"),
        contents: bytemuck::cast_slice(if all.is_empty() {
            &[[[0.0; 4]; 3]]
        } else {
            &all[..]
        }),
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
    });
    (rows, shown)
}

fn sky_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    target: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sky"),
        source: wgpu::ShaderSource::Wgsl(include_str!("sky.wgsl").into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sky"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sky"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        primitive: wgpu::PrimitiveState::default(),
        // Drawn first, behind everything, and leaves the depth alone.
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            targets: &[Some(wgpu::ColorTargetState {
                format: target,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Kit {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, target: wgpu::TextureFormat) -> Kit {
        let frame = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("zone frame"),
            size: (frame_len() * 16) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = |label, mode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: mode,
                address_mode_v: mode,
                address_mode_w: mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp: 8,
                ..Default::default()
            })
        };
        let tiled = sampler("tiled", wgpu::AddressMode::Repeat);
        let clamped = sampler("clamped", wgpu::AddressMode::ClampToEdge);
        let sampler_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("zone frame"),
            entries: &[
                uniform_entry(0),
                sampler_entry(1),
                sampler_entry(2),
                texture_entry(3, true),
                texture_entry(4, true),
                texture_entry(5, false),
                texture_entry(6, false),
            ],
        });
        let stand_in = sky(
            device,
            queue,
            [[0.36, 0.52, 0.78], [0.72, 0.80, 0.88], [0.30, 0.31, 0.28]],
        );
        let sky_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky"),
            size: std::mem::size_of::<SkyUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sky_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky"),
            entries: &[uniform_entry(0), sampler_entry(1), texture_entry(2, true)],
        });
        let blank = flat(device, queue, [255; 4]);
        let grey = flat(device, queue, [128, 128, 128, 255]);
        Kit {
            group: frame_group(
                device,
                &layout,
                &frame,
                [&tiled, &clamped],
                [&stand_in, &blank, &grey],
            ),
            frame,
            layout,
            tiled,
            clamped,
            blank,
            grey,
            sky_pipeline: sky_pipeline(device, &sky_layout, target),
            sky_buffer,
            sky_layout,
            target,
            compressed: device
                .features()
                .contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
        }
    }

    fn sky_group(&self, device: &wgpu::Device, env: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky"),
            layout: &self.sky_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.sky_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.clamped),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(env),
                },
            ],
        })
    }

    // Sets what the programs and the sky read once per frame: the camera, the lights and the fog.
    pub fn set_frame(&self, queue: &wgpu::Queue, camera: &Camera, aspect: f32, light: &Light) {
        let mut c = vec![[0.0f32; 4]; frame_len()];
        let mut put = |name: &str, values: &[[f32; 4]]| {
            if let Some(at) = frame_slot(name) {
                c[at..at + values.len()].copy_from_slice(values);
            }
        };
        let identity = Mat4::IDENTITY.to_cols_array_2d();
        let view = glam::camera::rh::view::look_to_mat4(camera.pos, camera.look_dir(), Vec3::Y);
        let to_world = view.inverse();
        let view_proj = camera.view_proj(aspect);
        put("worldMatrix", &identity);
        put("worldITMatrix", &identity);
        put("worldViewProjMatrix", &view_proj.to_cols_array_2d());
        put("worldViewMatrix", &view.to_cols_array_2d());
        // The programs take the camera's place from the last column.
        put(
            "viewITMatrix",
            &[0, 1, 2, 3].map(|row| to_world.row(row).to_array()),
        );
        let rgb = |c: [f32; 3]| [c[0], c[1], c[2], 1.0];
        put(
            "DirLightDirections",
            &light.directions.map(|d| d.extend(0.0).to_array()),
        );
        put("DirLightColors", &light.colors.map(rgb));
        put("PointLightParams", &[[0.0, 0.0, 1.0, 1.0]; 2]);
        put("ambientLightColor", &[rgb(light.ambient)]);
        put("latitudeParam", &[[1.0, 0.0, 1.0, 0.0]]);
        // No shadow maps: a zero strength leaves every pixel lit.
        put("shadowFadeParam", &[[0.0, 1.0, 0.0, 0.0]]);
        put("shadowProjMatrix3", &[[0.0, 0.0, 0.0, 1.0]]);
        let [start, end, power] = light.fog;
        put("fogParam", &[[start, end, power, 0.0]]);
        put("fogColor", &[light.fog_color]);
        // The game stops drawing most parts a few hundred metres out; an editor wants them all.
        put("pixelClippingDistance", &[[-1.0e9, 1.0e9, 0.0, 0.0]]);
        // Which Glare value feeds this is not known; the programs' output as is looks right,
        // and the weather's 0.5 at noon came out too dark.
        put("glareLdrScale", &[[1.0, 0.0, 0.0, 0.0]]);
        queue.write_buffer(&self.frame, 0, bytemuck::cast_slice(&c));
        let sky = SkyUniform {
            to_world: view_proj.inverse().to_cols_array_2d(),
            eye: camera.pos.extend(1.0).to_array(),
            fog: light.fog_color,
            params: [1.0, SKY_GAIN, 0.0, 0.0],
        };
        queue.write_buffer(&self.sky_buffer, 0, bytemuck::bytes_of(&sky));
    }

    // Safe to call off the main thread.
    pub fn image(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        image: &Image,
    ) -> wgpu::TextureView {
        let (w, h) = (image.width, image.height);
        let packed = match image.format {
            Format::Dxt1 => Some((dxt::Kind::Dxt1, wgpu::TextureFormat::Bc1RgbaUnorm)),
            Format::Dxt3 => Some((dxt::Kind::Dxt3, wgpu::TextureFormat::Bc2RgbaUnorm)),
            Format::Dxt5 => Some((dxt::Kind::Dxt5, wgpu::TextureFormat::Bc3RgbaUnorm)),
            Format::Bgra8 | Format::Bgrx8 => None,
        };
        let faces = image.faces.max(1);
        // A GPU that reads DXT blocks gets the file's bytes as they are. Its smallest copies
        // would be under one block wide, so those are left out.
        let direct = packed.filter(|_| self.compressed && w % 4 == 0 && h % 4 == 0);
        let (format, levels, data) = if let Some((_, format)) = direct {
            let levels = (0..image.levels)
                .take_while(|i| (w >> i) >= 4 && (h >> i) >= 4)
                .count() as u32;
            (format, levels, std::borrow::Cow::Borrowed(&image.data[..]))
        } else {
            let mut rgba = Vec::new();
            let mut at = 0;
            for i in (0..faces).flat_map(|_| 0..image.levels) {
                let (lw, lh) = ((w >> i).max(1), (h >> i).max(1));
                let size = image.format.bytes(lw, lh);
                let Some(level) = image.data.get(at..at + size) else {
                    return self.blank.clone();
                };
                at += size;
                if let Some((kind, _)) = packed {
                    let Some(px) = dxt::decode(kind, lw as usize, lh as usize, level) else {
                        return self.blank.clone();
                    };
                    rgba.extend(px);
                } else {
                    let opaque = image.format == Format::Bgrx8;
                    rgba.extend(
                        level
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .flat_map(|p| [p[2], p[1], p[0], if opaque { 255 } else { p[3] }]),
                    );
                }
            }
            (
                wgpu::TextureFormat::Rgba8Unorm,
                image.levels,
                std::borrow::Cow::Owned(rgba),
            )
        };
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: image.width,
                    height: image.height,
                    depth_or_array_layers: faces,
                },
                mip_level_count: levels.max(1),
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &data,
        );
        texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: (faces == 6).then_some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        })
    }

    fn pipeline(
        &self,
        device: &wgpu::Device,
        shader: &crate::zone::Shader,
        surface: Surface,
        material: &wgpu::BindGroupLayout,
    ) -> Option<wgpu::RenderPipeline> {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(shader.source.as_str().into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&self.layout), Some(material)],
            immediate_size: 0,
        });
        let mesh: Vec<wgpu::VertexAttribute> = shader
            .mesh_inputs
            .iter()
            .map(|&(location, packing, offset)| wgpu::VertexAttribute {
                format: match packing {
                    Packing::Snorm16x2 => wgpu::VertexFormat::Snorm16x2,
                    Packing::Snorm16x4 => wgpu::VertexFormat::Snorm16x4,
                    Packing::Unorm8x4 => wgpu::VertexFormat::Unorm8x4,
                    Packing::Half2 => wgpu::VertexFormat::Float16x2,
                    Packing::Half4 => wgpu::VertexFormat::Float16x4,
                },
                offset: offset as u64,
                shader_location: location,
            })
            .collect();
        let rows: Vec<wgpu::VertexAttribute> = shader
            .placement_inputs
            .iter()
            .enumerate()
            .filter_map(|(row, location)| {
                Some(wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: row as u64 * 16,
                    shader_location: (*location)?,
                })
            })
            .collect();
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("zone part"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: shader.stride as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &mesh,
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: 48,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &rows,
                    }),
                ],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState {
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: (!surface.two_sided).then_some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(depth_state(surface)),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: self.target,
                    blend: surface.blends().then_some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: if surface.blends() {
                        wgpu::ColorWrites::COLOR
                    } else {
                        wgpu::ColorWrites::ALL
                    },
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        // On native the answer is ready at once; a program the GPU refuses is skipped.
        let mut error = std::pin::pin!(scope.pop());
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        match error.as_mut().poll(&mut context) {
            std::task::Poll::Ready(None) => Some(pipeline),
            _ => None,
        }
    }

    // The frame group and sky for a zone that has its own environment map.
    fn env_groups(
        &self,
        device: &wgpu::Device,
        zone: &Zone<wgpu::TextureView>,
    ) -> Option<(wgpu::BindGroup, wgpu::BindGroup)> {
        let env = zone.images.get(zone.env?)?;
        let frame = frame_group(
            device,
            &self.layout,
            &self.frame,
            [&self.tiled, &self.clamped],
            [env, &self.blank, &self.grey],
        );
        Some((frame, self.sky_group(device, env)))
    }

    // Uploads a zone whose images are already on the GPU, freeing each mesh once it is sent.
    // Safe to call off the main thread.
    pub fn build(
        &self,
        device: &wgpu::Device,
        mut zone: Zone<wgpu::TextureView>,
        job: &Job,
    ) -> Scene {
        let mut layouts: HashMap<usize, wgpu::BindGroupLayout> = HashMap::new();
        for shader in &zone.shaders {
            layouts.entry(shader.textures).or_insert_with(|| {
                let mut entries = vec![uniform_entry(0)];
                entries.extend((0..shader.textures).map(|k| texture_entry(k as u32 + 1, false)));
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("zone material"),
                    entries: &entries,
                })
            });
        }
        // Each program the parts use, once for every way it is drawn.
        let mut programs: Vec<(usize, Surface)> = Vec::new();
        let mut built: HashMap<(usize, Surface), usize> = HashMap::new();
        for part in &zone.parts {
            built.entry((part.shader, part.surface)).or_insert_with(|| {
                programs.push((part.shader, part.surface));
                programs.len() - 1
            });
        }
        // The GPU's compiler takes far longer over these than anything else in a load does, so
        // they are made on every core at once.
        let pipelines: Vec<Option<wgpu::RenderPipeline>> = job
            .each(Step::Programs, &programs, |&(shader, surface)| {
                let shader = zone.shaders.get(shader)?;
                self.pipeline(device, shader, surface, layouts.get(&shader.textures)?)
            })
            .into_iter()
            .map(Option::flatten)
            .collect();
        let placements = std::mem::take(&mut zone.placements);
        let spheres = std::mem::take(&mut zone.spheres);
        let (rows, shown) = upload_rows(device, &placements);
        let mut skipped = 0;
        let mut parts = Vec::with_capacity(zone.parts.len());
        for part in std::mem::take(&mut zone.parts) {
            let shader = &zone.shaders[part.shader];
            let pipeline = built[&(part.shader, part.surface)];
            if pipelines[pipeline].is_none() {
                skipped += 1;
                continue;
            }
            let constants = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("zone material"),
                contents: bytemuck::cast_slice(&part.constants),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let mut entries = vec![wgpu::BindGroupEntry {
                binding: 0,
                resource: constants.as_entire_binding(),
            }];
            for (k, image) in part.textures.iter().enumerate() {
                let view = image
                    .and_then(|i| zone.images.get(i))
                    .unwrap_or(&self.blank);
                entries.push(wgpu::BindGroupEntry {
                    binding: k as u32 + 1,
                    resource: wgpu::BindingResource::TextureView(view),
                });
            }
            parts.push(Part {
                pipeline,
                group: device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &layouts[&shader.textures],
                    entries: &entries,
                }),
                vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("zone vertices"),
                    contents: &part.vertices,
                    usage: wgpu::BufferUsages::VERTEX,
                }),
                indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("zone indices"),
                    contents: bytemuck::cast_slice(&part.indices),
                    usage: wgpu::BufferUsages::INDEX,
                }),
                index_count: part.indices.len() as u32,
                placements: part.placements,
            });
        }
        let (frame, sky) = self.env_groups(device, &zone).unzip();
        Scene {
            pipelines,
            placements,
            spheres,
            rows,
            shown,
            scratch: Vec::new(),
            parts,
            frame,
            sky,
            light: zone.light,
            skipped,
        }
    }

    pub fn paint(&self, pass: &mut wgpu::RenderPass<'static>, scene: &Scene) {
        if let Some(sky) = &scene.sky {
            pass.set_pipeline(&self.sky_pipeline);
            pass.set_bind_group(0, sky, &[]);
            pass.draw(0..3, 0..1);
        }
        pass.set_bind_group(0, scene.frame.as_ref().unwrap_or(&self.group), &[]);
        let mut current = usize::MAX;
        for part in &scene.parts {
            let (Some(pipeline), Some(&(start, count))) = (
                scene.pipelines[part.pipeline].as_ref(),
                scene.shown.get(part.placements),
            ) else {
                continue;
            };
            if count == 0 {
                continue;
            }
            if current != part.pipeline {
                pass.set_pipeline(pipeline);
                current = part.pipeline;
            }
            pass.set_bind_group(1, &part.group, &[]);
            pass.set_vertex_buffer(0, part.vertices.slice(..));
            let (from, to) = (u64::from(start), u64::from(start + count));
            pass.set_vertex_buffer(1, scene.rows.slice(from * ROW_BYTES..to * ROW_BYTES));
            pass.set_index_buffer(part.indices.slice(..), wgpu::IndexFormat::Uint16);
            pass.draw_indexed(0..part.index_count, 0, 0..count);
        }
    }
}

impl Scene {
    // Keeps to the places the camera sees, so what is behind it or too small to see is not drawn.
    pub fn cull(&mut self, queue: &wgpu::Queue, frustum: &Frustum) {
        self.scratch.clear();
        self.shown.clear();
        for (rows, spheres) in self.placements.iter().zip(&self.spheres) {
            let start = self.scratch.len() as u32;
            for (row, s) in rows.iter().zip(spheres) {
                if frustum.sees(Vec3::new(s[0], s[1], s[2]), s[3]) {
                    self.scratch.push(*row);
                }
            }
            self.shown.push((start, self.scratch.len() as u32 - start));
        }
        if !self.scratch.is_empty() {
            queue.write_buffer(&self.rows, 0, bytemuck::cast_slice(&self.scratch));
        }
    }
}
