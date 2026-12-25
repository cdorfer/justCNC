//! 3D view, drawn into its own texture.
use crate::{P3, grid::Grid, mesh::Mesh, ops::{Kind, Path}, project::{Flip, Project, Stock}, tool::Tool, vector::Region};
use bytemuck::{Pod, Zeroable};
use eframe::{egui, egui_wgpu::{RenderState, wgpu}};
use rayon::prelude::*;
use wgpu::util::DeviceExt;

/// Node spacing of the carved block on screen, fine enough for one node per pixel.
pub fn view_step(s: &Stock) -> f64 {
    0.1f64.max(s.width.max(s.height) / 880.0)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    pos: [f32; 3],
    normal: [f32; 3],
    color: [f32; 3],
}

struct Buffers {
    v: wgpu::Buffer,
    i: Option<wgpu::Buffer>,
    n: u32,
}

/// Carved block. Its shape lives in a height texture, so a new state is only a small upload.
struct Relief {
    /// Heights of the front and back.
    textures: [wgpu::Texture; 2],
    bind: wgpu::BindGroup,
    index: wgpu::Buffer,
    n: u32,
    size: [usize; 2],
    uniform: [f32; 16],
}

/// Looks at the block in the setup of the side that faces the viewer.
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub dist: f32,
    pub target: [f32; 3],
    /// Extra yaw and pitch that fade out after `turn` and `straighten`.
    swing: [f32; 2],
    left: f32,
    /// Drag in progress: sideways direction, and how far it has tilted the block.
    held: Option<(f32, f32)>,
}

/// The same angle between -180 and 180 degrees.
fn wrap(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (a + PI).rem_euclid(TAU) - PI
}

impl Camera {
    pub fn fit(w: f64, h: f64, t: f64) -> Camera {
        Camera { yaw: -0.55, pitch: 0.85, dist: w.hypot(h) as f32 * 1.95, target: [w as f32 / 2.0, h as f32 / 2.0, -t as f32 / 2.0], swing: [0.0; 2], left: 0.0, held: None }
    }
    /// Describes the very same view in the setup of the other side.
    fn swap(&mut self, p: &Project) {
        use std::f32::consts::PI;
        self.target = p.turned(self.target.map(|v| v as f64)).map(|v| v as f32);
        self.yaw = wrap(if p.flip == Flip::LeftRight { PI - self.yaw } else { -self.yaw });
        self.pitch = wrap(self.pitch + PI);
    }
    /// Follows the hand, nothing else. One drag turns the block over once at most.
    /// Returns true when the other side faces the viewer now.
    pub fn drag(&mut self, p: &Project, dx: f32, dy: f32) -> bool {
        use std::f32::consts::PI;
        const PER_POINT: f32 = 0.005;
        if self.held.is_none() {
            // Catch the block where it is, also in the middle of a movement.
            (self.yaw, self.pitch) = self.angles();
            self.left = 0.0;
            // Upside down, the near side moves the other way.
            self.held = Some((if self.pitch.cos() < 0.0 { -1.0 } else { 1.0 }, 0.0));
        }
        let (side, tilted) = self.held.as_mut().unwrap();
        self.yaw = wrap(self.yaw - dx * PER_POINT * *side);
        let now = (*tilted + dy * PER_POINT).clamp(-PI, PI);
        self.pitch = wrap(self.pitch + now - *tilted);
        *tilted = now;
        // Well past the edge, so that a shaky hand there does not switch back and forth.
        let over = self.pitch.sin() < -0.14;
        if over {
            self.swap(p);
        }
        over
    }
    pub fn release(&mut self) {
        self.held = None;
    }
    /// Whether texts on the facing side can be read.
    pub fn upright(&self) -> bool {
        self.pitch.cos() > -1e-3 && self.yaw.cos() > 0.0
    }
    /// Moves to an upright view of the facing side.
    pub fn straighten(&mut self) {
        self.move_to([-0.55, 0.85]);
    }
    fn move_to(&mut self, to: [f32; 2]) {
        let (yaw, pitch) = self.angles();
        self.swing = [wrap(yaw - to[0]), wrap(pitch - to[1])];
        [self.yaw, self.pitch] = to;
        self.left = 1.0;
    }
    /// Turns the block over to an upright view of the other side.
    pub fn turn(&mut self, p: &Project) {
        let to = if self.upright() && self.pitch > 0.1 { [self.yaw, self.pitch] } else { [-0.55, 0.85] };
        (self.yaw, self.pitch) = self.angles();
        self.left = 0.0;
        self.swap(p);
        self.move_to(to);
    }
    /// Carries on with a movement. Returns whether it is still going on.
    pub fn settle(&mut self, dt: f32) -> bool {
        self.left = (self.left - dt / 0.6).max(0.0);
        self.left > 0.0
    }
    fn angles(&self) -> (f32, f32) {
        let k = self.left * self.left * (3.0 - 2.0 * self.left);
        (self.yaw + self.swing[0] * k, self.pitch + self.swing[1] * k)
    }
    fn axes(&self) -> [[f32; 3]; 3] {
        let (yaw, pitch) = self.angles();
        let ((sy, cy), (sp, cp)) = (yaw.sin_cos(), pitch.sin_cos());
        [[cy, sy, 0.0], [-sy * sp, cy * sp, cp], [sy * cp, -cy * cp, sp]]
    }
    pub fn pan(&mut self, dx: f32, dy: f32) {
        let [r, u, _] = self.axes();
        for k in 0..3 {
            self.target[k] += (-r[k] * dx + u[k] * dy) * self.dist;
        }
    }
    /// Position in the picture, 0 to 1 from the top left, for a point in front of the camera.
    pub fn project(&self, p: [f32; 3], aspect: f32) -> Option<[f32; 2]> {
        let m = self.matrix(aspect);
        let c: [f32; 4] = std::array::from_fn(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r]);
        (c[3] > 1e-3).then(|| [0.5 + 0.5 * c[0] / c[3], 0.5 - 0.5 * c[1] / c[3]])
    }
    fn matrix(&self, aspect: f32) -> [[f32; 4]; 4] {
        let [r, u, b] = self.axes();
        let eye: [f32; 3] = std::array::from_fn(|k| self.target[k] + b[k] * self.dist);
        let dot = |a: [f32; 3]| a[0] * eye[0] + a[1] * eye[1] + a[2] * eye[2];
        let f = 1.0 / (0.6f32 / 2.0).tan();
        let (near, far) = (self.dist * 0.02, self.dist * 20.0);
        let (a, c) = (far / (near - far), near * far / (near - far));
        let (sx, sy) = (f / aspect, f);
        let t = [-dot(r), -dot(u), -dot(b)];
        let col = |k: usize| [r[k] * sx, u[k] * sy, b[k] * a, -b[k]];
        [col(0), col(1), col(2), [t[0] * sx, t[1] * sy, t[2] * a + c, -t[2]]]
    }
}

pub struct View {
    solid: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    outside: wgpu::RenderPipeline,
    carved: wgpu::RenderPipeline,
    heights: wgpu::BindGroupLayout,
    relief: Option<Relief>,
    tool: Option<Buffers>,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    surface: Option<Buffers>,
    path: Option<Buffers>,
    /// See-through block: faces and edges, with its size.
    block: Option<(Buffers, [f32; 3])>,
    /// What the current picture shows; None after any change of content.
    last: Option<([f32; 16], egui::Color32, f32)>,
    target: Option<(wgpu::TextureView, wgpu::TextureView, wgpu::TextureView, [u32; 2], egui::TextureId)>,
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SHADER: &str = r#"
// block: width, length, thickness, and 1 when parts outside it should be marked.
// Everything is stored in the front setup. m and turn bring it into the setup being looked at.
// block: limits for marking a model, w = 1 when that is wanted.
// size: width, length, thickness. dims: nodes, and 1 when the block turns front to back.
struct U { m: mat4x4<f32>, light: vec4<f32>, block: vec4<f32>, size: vec4<f32>, dims: vec4<i32>, raw: vec4<f32>, cut: vec4<f32>, turn: vec4<f32> };
@group(0) @binding(0) var<uniform> u: U;
struct V { @builtin(position) p: vec4<f32>, @location(0) n: vec3<f32>, @location(1) c: vec3<f32>, @location(2) w: vec3<f32>, @location(3) wall: f32, @location(4) skin: f32 };
@vertex fn vs(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) c: vec3<f32>) -> V {
    var o: V; o.p = u.m * vec4(p, 1.0); o.n = n * u.turn.xyz; o.c = c; o.w = p; o.wall = 1.0; return o;
}
@group(1) @binding(0) var front: texture_2d<f32>;
@group(1) @binding(1) var back: texture_2d<f32>;
fn front_z(i: i32, j: i32) -> f32 {
    return max(textureLoad(front, clamp(vec2(i, j), vec2(0), u.dims.xy - 1), 0).r, -u.size.z);
}
fn back_z(i: i32, j: i32) -> f32 {
    return max(textureLoad(back, clamp(vec2(i, j), vec2(0), u.dims.xy - 1), 0).r, -u.size.z);
}
fn node_xy(i: i32, j: i32) -> vec2<f32> {
    let last = u.dims.xy - 1;
    return vec2<f32>(clamp(vec2(i, j), vec2(0), last)) / vec2<f32>(last) * u.size.xy;
}
// The same column of material, counted from the other side.
fn across(i: i32, j: i32) -> vec2<i32> {
    if u.dims.z == 1 { return vec2(i, u.dims.y - 1 - j); }
    return vec2(u.dims.x - 1 - i, j);
}
fn wood(p: vec2<f32>, z: f32) -> vec3<f32> {
    let grain = 1.0 + u.cut.w * sin(p.y * 1.3 + sin(p.x * 0.05) * 2.0 + z * 0.8);
    return select(u.raw.xyz, u.cut.xyz, z < -0.001) * grain;
}
// Vertices: front surface, then the four walls, then back surface.
@vertex fn block_vs(@builtin(vertex_index) id: u32) -> V {
    let nx = u.dims.x; let ny = u.dims.y;
    let walls = 4 * (nx + ny);
    let a = i32(id);
    var o: V;
    if a < nx * ny {
        let i = a % nx; let j = a / nx;
        let z = front_z(i, j);
        let l = node_xy(i - 1, j - 1); let r = node_xy(i + 1, j + 1);
        let q = across(i, j);
        o.n = vec3((front_z(i - 1, j) - front_z(i + 1, j)) / (r.x - l.x), (front_z(i, j - 1) - front_z(i, j + 1)) / (r.y - l.y), 1.0);
        o.w = vec3(node_xy(i, j), z);
        o.c = wood(o.w.xy, z);
        o.wall = z + u.size.z + back_z(q.x, q.y);
        o.skin = 1.0;
    } else if a < nx * ny + walls {
        let k = a - nx * ny;
        let n = k / 2;
        var i = 0; var j = 0;
        if n < nx { i = n; o.n = vec3(0.0, -1.0, 0.0); }
        else if n < 2 * nx { i = n - nx; j = ny - 1; o.n = vec3(0.0, 1.0, 0.0); }
        else if n < 2 * nx + ny { j = n - 2 * nx; o.n = vec3(-1.0, 0.0, 0.0); }
        else { i = nx - 1; j = n - 2 * nx - ny; o.n = vec3(1.0, 0.0, 0.0); }
        let q = across(i, j);
        let top = front_z(i, j); let low = -u.size.z - back_z(q.x, q.y);
        o.w = vec3(node_xy(i, j), select(top, low, k % 2 == 1));
        o.c = u.raw.xyz * 0.9;
        o.wall = top - low;
    } else {
        let k = a - nx * ny - walls;
        let i = k % nx; let j = k / nx;
        let z = back_z(i, j);
        let l = node_xy(i - 1, j - 1); let r = node_xy(i + 1, j + 1);
        let q = across(i, j);
        let n = vec3((back_z(i - 1, j) - back_z(i + 1, j)) / (r.x - l.x), (back_z(i, j - 1) - back_z(i, j + 1)) / (r.y - l.y), 1.0);
        let p = node_xy(i, j);
        o.c = wood(p, z);
        if u.dims.z == 1 {
            o.n = n * vec3(1.0, -1.0, -1.0);
            o.w = vec3(p.x, u.size.y - p.y, -u.size.z - z);
        } else {
            o.n = n * vec3(-1.0, 1.0, -1.0);
            o.w = vec3(u.size.x - p.x, p.y, -u.size.z - z);
        }
        o.wall = front_z(q.x, q.y) + u.size.z + z;
        o.skin = 1.0;
    }
    o.n = o.n * u.turn.xyz;
    o.p = u.m * vec4(o.w, 1.0);
    return o;
}
@fragment fn solid(v: V, @builtin(front_facing) outer: bool) -> @location(0) vec4<f32> {
    // No material left between front and back: a real hole.
    if v.wall < 0.01 { discard; }
    // The inside of a carved surface would only show as a bright rim.
    if v.skin > 0.5 && !outer { discard; }
    // Undersides are lit like tops, so the relief stays readable from the back.
    let up = normalize(v.n);
    let n = select(up, -up, up.z < -0.001);
    let key = max(dot(n, u.light.xyz), 0.0);
    let sky = 0.5 + 0.5 * n.z;
    return vec4(v.c * (0.24 + 0.18 * sky + 0.80 * key), 1.0);
}
// Only what sticks out of the block; the rest is already part of the solid block.
@fragment fn outside(v: V) -> @location(0) vec4<f32> {
    let e = 0.02;
    if all(v.w >= vec3(-e, -e, -u.block.z - e)) && all(v.w <= vec3(u.block.xy + e, e)) { discard; }
    let up = normalize(v.n);
    let n = select(up, -up, up.z < -0.001);
    return vec4(vec3(0.92, 0.27, 0.20) * (0.33 + 0.09 * n.z + 0.80 * max(dot(n, u.light.xyz), 0.0)), 1.0);
}
@fragment fn line(v: V) -> @location(0) vec4<f32> { return vec4(v.c, 1.0); }
"#;

impl View {
    pub fn new(rs: &RenderState) -> View {
        let d = &rs.device;
        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let uniform = d.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: 176, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        });
        let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None, layout: &layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
        });
        let pl = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let heights = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[0, 1].map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }),
        });
        let relief_layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&layout), Some(&heights)], immediate_size: 0 });
        let buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: 36,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3],
        })];
        let make = |entry: &str, topology, bias: i32, relief: bool| {
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(if relief { &relief_layout } else { &pl }),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(if relief { "block_vs" } else { "vs" }),
                    compilation_options: Default::default(),
                    buffers: if relief { &[] } else { &buffers },
                },
                primitive: wgpu::PrimitiveState { topology, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState { constant: bias, slope_scale: bias as f32, clamp: 0.0 },
                }),
                multisample: wgpu::MultisampleState { count: 4, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        View {
            solid: make("solid", wgpu::PrimitiveTopology::TriangleList, 2, false),
            carved: make("solid", wgpu::PrimitiveTopology::TriangleList, 2, true),
            lines: make("line", wgpu::PrimitiveTopology::LineList, 0, false),
            outside: make("outside", wgpu::PrimitiveTopology::TriangleList, 2, false),
            uniform, bind, heights, relief: None, tool: None, surface: None, path: None, block: None, last: None, target: None,
        }
    }

    fn upload(rs: &RenderState, v: &[Vertex], i: Option<&[u32]>) -> Option<Buffers> {
        if v.is_empty() {
            return None;
        }
        let make = |c: &[u8], usage| rs.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: c, usage });
        Some(Buffers {
            n: i.map_or(v.len(), |i| i.len()) as u32,
            v: make(bytemuck::cast_slice(v), wgpu::BufferUsages::VERTEX),
            i: i.map(|i| make(bytemuck::cast_slice(i), wgpu::BufferUsages::INDEX)),
        })
    }

    /// The block with both sides carved. Only sides marked in `new` are sent again.
    pub fn set_carved(&mut self, rs: &RenderState, sides: [&Grid; 2], new: [bool; 2], stock: &Stock, flip: Flip) {
        let step = view_step(stock);
        let count = |v: f64| (v / step).round().max(1.0) as usize + 1;
        let (nx, ny) = (count(stock.width), count(stock.height));
        let extent = wgpu::Extent3d { width: nx as u32, height: ny as u32, depth_or_array_layers: 1 };
        let fresh = self.relief.as_ref().is_none_or(|r| r.size != [nx, ny]);
        if fresh {
            let textures = [0, 1].map(|_| {
                rs.device.create_texture(&wgpu::TextureDescriptor {
                    label: None, size: extent, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::R32Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                })
            });
            let views = [0, 1].map(|k: usize| textures[k].create_view(&Default::default()));
            let entries = [0, 1].map(|k: usize| wgpu::BindGroupEntry { binding: k as u32, resource: wgpu::BindingResource::TextureView(&views[k]) });
            let bind = rs.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.heights, entries: &entries });
            let (w, h) = (nx as u32, ny as u32);
            let mut t: Vec<u32> = vec![];
            let surface = |t: &mut Vec<u32>, first: u32| {
                for j in 0..h - 1 {
                    for a in first + j * w..first + j * w + w - 1 {
                        t.extend([a, a + 1, a + w + 1, a, a + w + 1, a + w]);
                    }
                }
            };
            surface(&mut t, 0);
            let mut s = w * h;
            for len in [w, w, h, h] {
                for q in 0..len - 1 {
                    let a = s + q * 2;
                    t.extend([a, a + 1, a + 3, a, a + 3, a + 2]);
                }
                s += len * 2;
            }
            surface(&mut t, s);
            let index = rs.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&t), usage: wgpu::BufferUsages::INDEX });
            self.relief = Some(Relief { textures, bind, index, n: t.len() as u32, size: [nx, ny], uniform: [0.0; 16] });
        }
        let r = self.relief.as_mut().unwrap();
        for k in 0..2 {
            if !new[k] && !fresh {
                continue;
            }
            let g = sides[k];
            let resampled: Vec<f32>;
            let z = if (g.nx, g.ny) == (nx, ny) {
                &g.z
            } else {
                let (dx, dy) = (stock.width / (nx - 1) as f64, stock.height / (ny - 1) as f64);
                resampled = (0..nx * ny).into_par_iter().map(|a| g.sample((a % nx) as f64 * dx, (a / nx) as f64 * dy) as f32).collect();
                &resampled
            };
            rs.queue.write_texture(
                r.textures[k].as_image_copy(),
                bytemuck::cast_slice(z),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(nx as u32 * 4), rows_per_image: None },
                extent,
            );
        }
        let (raw, cut, rings) = stock.material.look();
        let int = |v: usize| f32::from_bits(v as u32);
        r.uniform = [
            stock.width as f32, stock.height as f32, stock.thickness as f32, 0.0,
            int(nx), int(ny), int(usize::from(flip == Flip::FrontBack)), 0.0,
            raw[0], raw[1], raw[2], 0.0,
            cut[0], cut[1], cut[2], rings,
        ];
        self.surface = None;
        self.block = None;
        self.last = None;
    }

    pub fn clear_tool(&mut self) {
        self.tool = None;
        self.last = None;
    }

    /// Cutter and a stretch of shank with the tip at the given point, or nothing.
    /// `place` brings points of its setup into the front setup.
    pub fn set_tool(&mut self, rs: &RenderState, tool: Option<(&Tool, P3)>, place: impl Fn(P3) -> P3) {
        self.last = None;
        self.tool = None;
        let Some((t, at)) = tool else { return };
        const AROUND: usize = 40;
        let r = t.radius();
        let mut ring: Vec<[f64; 2]> = (0..=24).map(|k| r * (k as f64 / 24.0 * std::f64::consts::FRAC_PI_2).sin()).map(|q| [q, t.profile(q)]).collect();
        let edge = ring[24][1] + t.diameter * 2.0;
        ring.extend([[r, edge], [r, edge], [r, edge + (t.diameter * 3.0).max(18.0)]]);
        let top = ring[ring.len() - 1][1];
        ring.push([0.0, top]);
        let mut v = vec![];
        for (k, w) in ring.windows(2).enumerate() {
            let (dr, dz) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
            if dr == 0.0 && dz == 0.0 {
                continue;
            }
            let color = if k < 25 { [0.88, 0.72, 0.36] } else { [0.62, 0.66, 0.70] };
            for a in 0..AROUND {
                let c = [a, a + 1].map(|a| (a as f64 / AROUND as f64 * std::f64::consts::TAU).sin_cos());
                let p = |e: usize, s: usize| {
                    let (sin, cos) = c[s];
                    let (n, zero) = (place([dz * cos, dz * sin, -dr]), place([0.0; 3]));
                    Vertex {
                        pos: place([at[0] + w[e][0] * cos, at[1] + w[e][0] * sin, at[2] + w[e][1]]).map(|c| c as f32),
                        normal: std::array::from_fn(|i| (n[i] - zero[i]) as f32),
                        color,
                    }
                };
                v.extend([p(0, 0), p(0, 1), p(1, 1), p(0, 0), p(1, 1), p(1, 0)]);
            }
        }
        self.tool = Self::upload(rs, &v, None);
    }

    /// The solid block with the model carved into it, the outline of the raw block,
    /// and in red whatever sticks out. Deeper than `limit` counts as outside too.
    pub fn set_model(&mut self, rs: &RenderState, m: &Mesh, shape: &Grid, limit: f64, stock: &Stock, flip: Flip) {
        let whole = Grid::new(0.0, 0.0, stock.width, stock.height, stock.width.max(stock.height), 0.0);
        self.set_carved(rs, [shape, &whole], [true; 2], stock, flip);
        let size = [stock.width, stock.height, stock.thickness].map(|v| v as f32);
        let limit = limit as f32;
        let inside = |p: &[f32; 3]| p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= size[0] && p[1] <= size[1] && p[2] <= 0.0 && p[2] >= -limit;
        let out: Vec<_> = m.tris.par_iter().filter(|t| !t.iter().all(inside)).collect();
        // Large meshes are thinned for display only.
        let v: Vec<Vertex> = out
            .iter()
            .step_by(out.len().div_ceil(3_000_000).max(1))
            .flat_map(|t| {
                let e = |a: usize| -> [f32; 3] { std::array::from_fn(|k| t[a][k] - t[0][k]) };
                let (a, b) = (e(1), e(2));
                let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
                t.map(|pos| Vertex { pos, normal: n, color: [0.0; 3] })
            })
            .collect();
        self.surface = Self::upload(rs, &v, None);
        let at = |k: usize| [(k & 1) as f32 * size[0], (k >> 1 & 1) as f32 * size[1], ((k >> 2) as f32 - 1.0) * size[2]];
        let color = stock.material.look().1.map(|c| (c * 1.1).min(1.0));
        let edges = [0, 1, 2, 3, 4, 5, 6, 7, 0, 2, 1, 3, 4, 6, 5, 7, 0, 4, 1, 5, 2, 6, 3, 7].map(|k| Vertex { pos: at(k), normal: [0.0; 3], color });
        self.block = Self::upload(rs, &edges, None).map(|e| (e, [size[0], size[1], limit]));
        self.last = None;
    }

    pub fn set_path(&mut self, rs: &RenderState, path: Option<&Path>, place: impl Fn(P3) -> P3) {
        let mut v = vec![];
        if let Some(p) = path {
            let mut at = [0.0, 0.0, p.safe];
            for m in &p.moves {
                let color = match m.kind {
                    Kind::Rapid => [0.95, 0.42, 0.30],
                    Kind::Plunge => [0.98, 0.80, 0.25],
                    Kind::Cut => [0.10, 0.42, 0.62],
                };
                for q in [at, m.p] {
                    v.push(Vertex { pos: place(q).map(|c| c as f32), normal: [0.0; 3], color });
                }
                at = m.p;
            }
        }
        self.path = Self::upload(rs, &v, None);
        self.last = None;
    }

    /// Artwork outlines on the block: shapes, whether they are selected, and whether they are on the back.
    pub fn set_outlines(&mut self, rs: &RenderState, project: &Project, art: &[(Vec<Region>, bool, bool)]) {
        let mut v = vec![];
        for (regions, on, back) in art {
            let color = if *on { [0.62, 0.07, 0.02] } else { [0.10, 0.36, 0.55] };
            for c in regions.iter().flatten() {
                for k in 0..c.len() {
                    for p in [c[k], c[(k + 1) % c.len()]] {
                        let q = [p[0], p[1], 0.05];
                        let q = if *back { project.turned(q) } else { q };
                        v.push(Vertex { pos: q.map(|c| c as f32), normal: [0.0; 3], color });
                    }
                }
            }
        }
        self.path = Self::upload(rs, &v, None);
        self.last = None;
    }

    /// Draws and returns the picture, seen in the back setup when `back` is given. `shown` is the visible share of the toolpath.
    pub fn draw(&mut self, rs: &RenderState, size: [u32; 2], cam: &Camera, back: Option<&Project>, bg: egui::Color32, shown: f32) -> egui::TextureId {
        let size = size.map(|s| s.clamp(8, 8192));
        if self.target.as_ref().is_none_or(|t| t.3 != size) {
            let tex = |format, samples, usage| {
                rs.device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: None,
                        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                        mip_level_count: 1,
                        sample_count: samples,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            };
            let at = wgpu::TextureUsages::RENDER_ATTACHMENT;
            let color = tex(FORMAT, 1, at | wgpu::TextureUsages::TEXTURE_BINDING);
            let mut r = rs.renderer.write();
            let id = match self.target.take() {
                Some(t) => {
                    r.update_egui_texture_from_wgpu_texture(&rs.device, &color, wgpu::FilterMode::Linear, t.4);
                    t.4
                }
                None => r.register_native_texture(&rs.device, &color, wgpu::FilterMode::Linear),
            };
            self.last = None;
            self.target = Some((color, tex(FORMAT, 4, at), tex(DEPTH, 4, at), size, id));
        }
        let (color, msaa, depth, _, id) = self.target.as_ref().unwrap();
        let mut m = cam.matrix(size[0] as f32 / size[1] as f32);
        let mut turn = [1.0f32; 3];
        if let Some(p) = back {
            let o = p.turned([0.0; 3]);
            turn = std::array::from_fn(|k| {
                let mut e = [0.0; 3];
                e[k] = 1.0;
                (p.turned(e)[k] - o[k]) as f32
            });
            m[3] = std::array::from_fn(|r| m[3][r] + (0..3).map(|k| m[k][r] * o[k] as f32).sum::<f32>());
            for k in 0..3 {
                m[k] = m[k].map(|v| v * turn[k]);
            }
        }
        let mut u = [0f32; 44];
        u[..16].copy_from_slice(bytemuck::cast_slice(&m));
        // Nothing changed: keep the picture instead of drawing it again.
        let now = (std::array::from_fn(|k| u[k]), bg, shown);
        if self.last == Some(now) {
            return *id;
        }
        self.last = Some(now);
        u[40..43].copy_from_slice(&turn);
        if let Some((_, s)) = &self.block {
            u[20..24].copy_from_slice(&[s[0], s[1], s[2], 1.0]);
        }
        if let Some(r) = &self.relief {
            u[24..40].copy_from_slice(&r.uniform);
        }
        u[16..19].copy_from_slice(&[-0.52, 0.42, 0.74]);
        rs.queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&u));
        let mut enc = rs.device.create_command_encoder(&Default::default());
        {
            let c = |v: u8| v as f64 / 255.0;
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: msaa,
                    depth_slice: None,
                    resolve_target: Some(color),
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: c(bg.r()), g: c(bg.g()), b: c(bg.b()), a: 1.0 }), store: wgpu::StoreOp::Discard },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.bind, &[]);
            if let Some(r) = &self.relief {
                pass.set_pipeline(&self.carved);
                pass.set_bind_group(1, &r.bind, &[]);
                pass.set_index_buffer(r.index.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..r.n, 0, 0..1);
            }
            for (b, pipeline) in self.surface.iter().map(|b| (b, &self.outside)).chain(self.tool.iter().map(|b| (b, &self.solid))) {
                pass.set_pipeline(pipeline);
                pass.set_vertex_buffer(0, b.v.slice(..));
                match &b.i {
                    Some(i) => {
                        pass.set_index_buffer(i.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(0..b.n, 0, 0..1);
                    }
                    None => pass.draw(0..b.n, 0..1),
                }
            }
            if let Some((edges, _)) = &self.block {
                pass.set_pipeline(&self.lines);
                pass.set_vertex_buffer(0, edges.v.slice(..));
                pass.draw(0..edges.n, 0..1);
            }
            if let Some(b) = &self.path {
                pass.set_pipeline(&self.lines);
                pass.set_vertex_buffer(0, b.v.slice(..));
                pass.draw(0..((b.n / 2) as f32 * shown.clamp(0.0, 1.0)) as u32 * 2, 0..1);
            }
        }
        rs.queue.submit([enc.finish()]);
        *id
    }
}
