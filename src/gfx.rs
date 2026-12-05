// Draws the zone into the egui render pass: collision mesh, region fill, lines and handles.

use crate::camera::{Camera, Frustum};
use crate::zonegfx::{Kit, Scene};
use bytemuck::{Pod, Zeroable};
use eframe::egui_wgpu::{self, wgpu};
use wgpu::util::DeviceExt;

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct Globals {
    pub view_proj: [[f32; 4]; 4],
    pub eye: [f32; 4],
    pub light: [f32; 4],
    pub height: [f32; 4],
    pub viewport: [f32; 4],
}

// One region's fill on the GPU. Cloning shares the buffer.
#[derive(Clone)]
pub struct Fill {
    vertices: wgpu::Buffer,
    count: u32,
}

impl Fill {
    pub fn new(device: &wgpu::Device, triangles: &[[f32; 3]]) -> Option<Fill> {
        if triangles.is_empty() {
            return None;
        }
        Some(Fill {
            vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("region fill"),
                contents: bytemuck::cast_slice(triangles),
                usage: wgpu::BufferUsages::VERTEX,
            }),
            count: triangles.len() as u32,
        })
    }
}

// One straight piece of a line, drawn `width` pixels wide.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Segment {
    pub a: [f32; 3],
    pub width: f32,
    pub b: [f32; 3],
    // Metres from the start of the path to `a`, so dashes run on across segments.
    pub along: f32,
    pub color: [f32; 4],
    // Dash on and off lengths in metres (off = 0 for a solid line), then this segment's length.
    pub dash: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct PointInstance {
    pub pos: [f32; 3],
    // Radius in pixels.
    pub size: f32,
    pub color: [f32; 4],
}

// One corner of the navmesh, in the colour of its area.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct NavVertex {
    pub pos: [f32; 3],
    pub color: [u8; 4],
}

struct Mesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

// A vertex buffer that is rewritten often and only ever grows.
struct Dynamic {
    buffer: wgpu::Buffer,
    capacity: u64,
    count: u32,
}

impl Dynamic {
    fn new(device: &wgpu::Device) -> Dynamic {
        Dynamic {
            buffer: Self::alloc(device, 1024),
            capacity: 1024,
            count: 0,
        }
    }

    fn alloc(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn set<T: Pod>(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, items: &[T]) {
        let bytes: &[u8] = bytemuck::cast_slice(items);
        if bytes.len() as u64 > self.capacity {
            self.capacity = (bytes.len() as u64).next_power_of_two();
            self.buffer = Self::alloc(device, self.capacity);
        }
        queue.write_buffer(&self.buffer, 0, bytes);
        self.count = items.len() as u32;
    }
}

pub struct Gfx {
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    terrain_pipeline: wgpu::RenderPipeline,
    fill_pipeline: wgpu::RenderPipeline,
    navmesh_pipeline: wgpu::RenderPipeline,
    segment_pipeline: wgpu::RenderPipeline,
    point_pipeline: wgpu::RenderPipeline,
    terrain: Option<Mesh>,
    navmesh: Option<Mesh>,
    // How much the navmesh shows, 0 to 1, and the same in the first of four floats for the GPU.
    navmesh_alpha: f32,
    navmesh_shown: Dynamic,
    kit: Kit,
    // The zone as the game draws it. While there is none, the collision mesh stands in.
    zone: Option<Scene>,
    fills: Vec<Fill>,
    fill_colors: Dynamic,
    segments: Dynamic,
    points: Dynamic,
}

// How one kind of thing is drawn. What is not listed here is the same for all of them.
struct Recipe<'a> {
    label: &'a str,
    vertex: &'a str,
    fragment: &'a str,
    attributes: &'a [wgpu::VertexAttribute],
    stride: usize,
    per_instance: bool,
    // A second buffer read once per draw, for what is the same across a whole mesh.
    per_draw: &'a [wgpu::VertexAttribute],
    topology: wgpu::PrimitiveTopology,
    // Opaque and written to depth. Pushed back a little, so things lying exactly on it still show.
    solid: bool,
    through_ground: bool,
}

struct Maker<'a> {
    device: &'a wgpu::Device,
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    target: wgpu::TextureFormat,
}

impl Maker<'_> {
    fn pipeline(&self, recipe: &Recipe) -> wgpu::RenderPipeline {
        let (constant, slope_scale) = if recipe.solid { (1, 1.0) } else { (0, 0.0) };
        let step_mode = if recipe.per_instance {
            wgpu::VertexStepMode::Instance
        } else {
            wgpu::VertexStepMode::Vertex
        };
        let depth_compare = if recipe.through_ground {
            wgpu::CompareFunction::Always
        } else {
            wgpu::CompareFunction::LessEqual
        };
        let buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: recipe.stride as u64,
                step_mode,
                attributes: recipe.attributes,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<[f32; 4]>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: recipe.per_draw,
            }),
        ];
        self.device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(recipe.label),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some(recipe.vertex),
                    buffers: &buffers[..if recipe.per_draw.is_empty() { 1 } else { 2 }],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: wgpu::PrimitiveState {
                    topology: recipe.topology,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(recipe.solid),
                    depth_compare: Some(depth_compare),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState {
                        constant,
                        slope_scale,
                        clamp: 0.0,
                    },
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some(recipe.fragment),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: self.target,
                        blend: (!recipe.solid).then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
    }
}

fn globals_binding(
    device: &wgpu::Device,
) -> (wgpu::Buffer, wgpu::BindGroupLayout, wgpu::BindGroup) {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("globals"),
        size: std::mem::size_of::<Globals>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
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
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    });
    (buffer, layout, group)
}

impl Gfx {
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat, kit: Kit) -> Gfx {
        use wgpu::PrimitiveTopology::{TriangleList, TriangleStrip};

        let (globals, globals_layout, globals_group) = globals_binding(device);
        let make = Maker {
            device,
            shader: device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("scene"),
                source: wgpu::ShaderSource::Wgsl(include_str!("scene.wgsl").into()),
            }),
            layout: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(&globals_layout)],
                immediate_size: 0,
            }),
            target,
        };
        Gfx {
            terrain_pipeline: make.pipeline(&Recipe {
                label: "terrain",
                vertex: "terrain_vs",
                fragment: "terrain_fs",
                attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                stride: std::mem::size_of::<[f32; 3]>(),
                per_instance: false,
                per_draw: &[],
                topology: TriangleList,
                solid: true,
                through_ground: false,
            }),
            fill_pipeline: make.pipeline(&Recipe {
                label: "region fill",
                vertex: "fill_vs",
                fragment: "fill_fs",
                attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                stride: std::mem::size_of::<[f32; 3]>(),
                per_instance: false,
                per_draw: &wgpu::vertex_attr_array![1 => Float32x4],
                topology: TriangleList,
                solid: false,
                through_ground: false,
            }),
            navmesh_pipeline: make.pipeline(&Recipe {
                label: "navmesh",
                vertex: "navmesh_vs",
                fragment: "fill_fs",
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Unorm8x4],
                stride: std::mem::size_of::<NavVertex>(),
                per_instance: false,
                per_draw: &wgpu::vertex_attr_array![2 => Float32x4],
                topology: TriangleList,
                solid: false,
                through_ground: false,
            }),
            segment_pipeline: make.pipeline(&Recipe {
                label: "lines",
                vertex: "segment_vs",
                fragment: "segment_fs",
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4
                ],
                stride: std::mem::size_of::<Segment>(),
                per_instance: true,
                per_draw: &[],
                topology: TriangleStrip,
                solid: false,
                through_ground: false,
            }),
            // Handles stay visible through the ground.
            point_pipeline: make.pipeline(&Recipe {
                label: "points",
                vertex: "point_vs",
                fragment: "point_fs",
                attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
                stride: std::mem::size_of::<PointInstance>(),
                per_instance: true,
                per_draw: &[],
                topology: TriangleStrip,
                solid: false,
                through_ground: true,
            }),
            globals,
            globals_group,
            terrain: None,
            navmesh: None,
            navmesh_alpha: 0.0,
            navmesh_shown: Dynamic::new(device),
            kit,
            zone: None,
            fills: Vec::new(),
            fill_colors: Dynamic::new(device),
            segments: Dynamic::new(device),
            points: Dynamic::new(device),
        }
    }

    pub fn set_terrain(&mut self, device: &wgpu::Device, mesh: Option<(&[[f32; 3]], &[u32])>) {
        self.terrain = mesh.map(|(positions, indices)| Mesh {
            vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("terrain vertices"),
                contents: bytemuck::cast_slice(positions),
                usage: wgpu::BufferUsages::VERTEX,
            }),
            indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("terrain indices"),
                contents: bytemuck::cast_slice(indices),
                usage: wgpu::BufferUsages::INDEX,
            }),
            count: indices.len() as u32,
        });
    }

    pub fn set_navmesh(&mut self, device: &wgpu::Device, mesh: Option<(&[NavVertex], &[u32])>) {
        self.navmesh = mesh
            .filter(|(_, i)| !i.is_empty())
            .map(|(vertices, indices)| Mesh {
                vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("navmesh vertices"),
                    contents: bytemuck::cast_slice(vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                }),
                indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("navmesh indices"),
                    contents: bytemuck::cast_slice(indices),
                    usage: wgpu::BufferUsages::INDEX,
                }),
                count: indices.len() as u32,
            });
    }

    pub fn set_navmesh_shown(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, shown: f32) {
        if shown.to_bits() != self.navmesh_alpha.to_bits() {
            self.navmesh_alpha = shown;
            self.navmesh_shown
                .set(device, queue, &[[shown, 0.0, 0.0, 0.0]]);
        }
    }

    pub fn set_zone(&mut self, zone: Option<Scene>) {
        self.zone = zone;
    }

    // The zone's light, or a plain one when only the collision mesh is shown.
    pub fn set_frame(&mut self, queue: &wgpu::Queue, camera: &Camera, aspect: f32, height: f32) {
        let light = self.zone.as_ref().map(|z| z.light).unwrap_or_default();
        self.kit.set_frame(queue, camera, aspect, &light);
        if let Some(zone) = &mut self.zone {
            zone.cull(queue, &Frustum::new(camera, aspect, height));
        }
    }

    pub fn set_globals(&self, queue: &wgpu::Queue, globals: &Globals) {
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(globals));
    }

    pub fn set_fills(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        fills: Vec<Fill>,
        colors: &[[f32; 4]],
    ) {
        self.fills = fills;
        self.fill_colors.set(device, queue, colors);
    }

    pub fn set_segments(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        segments: &[Segment],
    ) {
        self.segments.set(device, queue, segments);
    }

    pub fn set_points(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        points: &[PointInstance],
    ) {
        self.points.set(device, queue, points);
    }

    fn paint(&self, pass: &mut wgpu::RenderPass<'static>) {
        if let Some(zone) = &self.zone {
            self.kit.paint(pass, zone);
        }
        pass.set_bind_group(0, &self.globals_group, &[]);
        if let Some(mesh) = self.terrain.as_ref().filter(|_| self.zone.is_none()) {
            pass.set_pipeline(&self.terrain_pipeline);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.count, 0, 0..1);
        }
        if let Some(mesh) = self.navmesh.as_ref().filter(|_| self.navmesh_alpha > 0.0) {
            pass.set_pipeline(&self.navmesh_pipeline);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_vertex_buffer(1, self.navmesh_shown.buffer.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.count, 0, 0..1);
        }
        if !self.fills.is_empty() {
            pass.set_pipeline(&self.fill_pipeline);
            pass.set_vertex_buffer(1, self.fill_colors.buffer.slice(..));
            for (i, fill) in (0u32..).zip(&self.fills) {
                pass.set_vertex_buffer(0, fill.vertices.slice(..));
                pass.draw(0..fill.count, i..i + 1);
            }
        }
        if self.segments.count > 0 {
            pass.set_pipeline(&self.segment_pipeline);
            pass.set_vertex_buffer(0, self.segments.buffer.slice(..));
            pass.draw(0..4, 0..self.segments.count);
        }
        if self.points.count > 0 {
            pass.set_pipeline(&self.point_pipeline);
            pass.set_vertex_buffer(0, self.points.buffer.slice(..));
            pass.draw(0..4, 0..self.points.count);
        }
    }
}

// The paint callback egui runs for the 3D view.
pub struct Draw;

impl egui_wgpu::CallbackTrait for Draw {
    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(gfx) = resources.get::<Gfx>() {
            gfx.paint(pass);
        }
    }
}
