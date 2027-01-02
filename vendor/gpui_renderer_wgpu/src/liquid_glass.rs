use crate::glass_region::{self as sampling};
use gpui::GlassBackdrop;
use parking_lot::Mutex;
use std::sync::{Arc, OnceLock};
use wgpu::{self as gpu, util::DeviceExt};

const MAX_LEVELS: usize = sampling::MAX_MIP as usize + 1;

#[derive(Clone, Copy, Default)]
struct Region {
    x: u32,
    y: u32,
    right: u32,
    bottom: u32,
}

// The outer silhouette hairline reaches 1.5 * scale whenever the lens is
// active, non-contrast, and has refracting members; groups also include the
// exterior drop shadow. Copy and rasterize the full extent so standalone
// lenses do not clip their hairline.
fn paint_outset(lens: &GlassBackdrop) -> f32 {
    if lens.inactive
        || lens.increased_contrast != 0
        || lens.members == 0
        || !lens.scale.is_finite()
        || lens.scale <= 0.
    {
        return 0.;
    }
    (1.5 * lens.scale)
        .ceil()
        .max(lens.group_edge.shadow_outset(lens.scale))
}

fn full_regions(w: u32, h: u32) -> [Region; MAX_LEVELS] {
    std::array::from_fn(|i| Region {
        x: 0,
        y: 0,
        right: (w >> i).max(1),
        bottom: (h >> i).max(1),
    })
}

// Keep texture dimensions and sampling coordinates unchanged. Only update
// the parts of each level that can contribute to this lens. The entire
// lens matters even under a narrow clip: button contrast samples its center
// and both arms. See the tap positions in shaders/glass.wgsl.
fn backdrop_regions(
    lens: sampling::Lens,
    width: u32,
    height: u32,
    last: usize,
) -> [Region; MAX_LEVELS] {
    if lens.transposed_button() {
        return full_regions(width, height);
    }
    let pad = lens.inward_padding().unwrap_or_else(|| {
        sampling::general_padding(lens.scale, lens.bend, lens.frost, lens.edge())
    });
    let mut regions = [Region::default(); MAX_LEVELS];
    let extent = |n: u32, level: usize| (n >> level).max(1u32);
    let axis = |lo: f32, hi: f32, n: u32| {
        let coarse = extent(n, last);
        let scale = coarse as f64 / n as f64;
        // Include both texels of the coarsest bilinear footprint.
        let a = ((f64::from(lo - pad) * scale).floor() - 1.).max(0.0) as u32;
        let b = ((f64::from(hi + pad) * scale).ceil() + 1.).max(0.0) as u32;
        (a.min(coarse), b.min(coarse))
    };
    let [left, top, w, h] = lens.bounds;
    let (x, right) = axis(left, left + w, width);
    let (y, bottom) = axis(top, top + h, height);
    regions[last] = Region {
        x,
        y,
        right,
        bottom,
    };
    // A destination texel samples its center via normalized UVs. Project
    // the edges outward at each step, including for odd sizes and 1 px axes.
    for level in (0..last).rev() {
        let child = regions[level + 1];
        let source = |a: u32, b: u32, n: u32| {
            let src = u64::from(extent(n, level));
            let dst = u64::from(extent(n, level + 1));
            (
                (u64::from(a) * src / dst) as u32,
                (u64::from(b) * src).div_ceil(dst) as u32,
            )
        };
        let (x, right) = source(child.x, child.right, width);
        let (y, bottom) = source(child.y, child.bottom, height);
        regions[level] = Region {
            x,
            y,
            right,
            bottom,
        };
    }
    regions
}

fn pass_regions(copy: [u32; 4], width: u32, height: u32, last: usize) -> [Region; MAX_LEVELS] {
    let [rx, ry, rw, rh] = copy;
    if rx == 0 && ry == 0 && rw == width && rh == height {
        return full_regions(width, height);
    }
    let mut regions = [Region::default(); MAX_LEVELS];
    let extent = |n: u32, level: usize| (n >> level).max(1u32);
    let coarse_bounds = |start: u32, len: u32, n: u32| {
        let coarse = extent(n, last);
        let a = (u64::from(start) * u64::from(coarse) / u64::from(n)) as u32;
        let b = (u64::from(start + len) * u64::from(coarse)).div_ceil(u64::from(n)) as u32;
        (a.min(coarse), b.min(coarse))
    };
    let (x, right) = coarse_bounds(rx, rw, width);
    let (y, bottom) = coarse_bounds(ry, rh, height);
    regions[last] = Region {
        x,
        y,
        right,
        bottom,
    };
    for level in (0..last).rev() {
        let child = regions[level + 1];
        let source = |a: u32, b: u32, n: u32| {
            let src = u64::from(extent(n, level));
            let dst = u64::from(extent(n, level + 1));
            (
                (u64::from(a) * src / dst) as u32,
                (u64::from(b) * src).div_ceil(dst) as u32,
            )
        };
        let (x, right) = source(child.x, child.right, width);
        let (y, bottom) = source(child.y, child.bottom, height);
        regions[level] = Region {
            x,
            y,
            right,
            bottom,
        };
    }
    regions
}

pub(crate) fn material(lens: &GlassBackdrop) -> [f32; 28] {
    let bounds = lens.bounds;
    let half = [bounds.size.width.0 * 0.5, bounds.size.height.0 * 0.5];
    let [falloff, filtering] = lens.group_edge.normalized();
    [
        bounds.origin.x.0 + half[0],
        bounds.origin.y.0 + half[1],
        half[0],
        half[1],
        lens.radius,
        lens.scale,
        lens.bend,
        lens.frost,
        lens.strength,
        if lens.dark { 1. } else { 0. },
        if lens.inactive { 1. } else { 0. },
        f32::from(lens.increased_contrast),
        lens.brightness,
        lens.center_offset,
        lens.spacing,
        f32::from(lens.members),
        lens.diameters[0],
        lens.diameters[1],
        lens.diameters[2],
        f32::from(u8::from(lens.vertical) | (u8::from(lens.button) << 1)),
        f32::from(lens.group_edge.diffusion) / 255.,
        lens.finish.rim_width,
        lens.finish.highlight,
        lens.finish.halo,
        lens.finish.saturation,
        falloff,
        filtering,
        lens.group_edge.shadow_strength(),
    ]
}

type PipelineSlot = Arc<OnceLock<gpu::RenderPipeline>>;

// A late request and completion of the switch draw can arrive in either order.
// Decide who submits the surface draw under a short lock, never hold it over GPU work.
#[derive(Default)]
enum SurfaceWork {
    #[default]
    Idle,
    WaitingForLift,
    Queued,
    Claimed,
}

#[derive(Default)]
struct SurfaceSlot {
    pipeline: OnceLock<gpu::RenderPipeline>,
    work: Mutex<SurfaceWork>,
}

impl SurfaceSlot {
    fn request(&self) -> bool {
        if self.pipeline.get().is_some() {
            return false;
        }
        let mut work = self.work.lock();
        match *work {
            SurfaceWork::Idle => {
                *work = SurfaceWork::Claimed;
                true
            }
            SurfaceWork::WaitingForLift => {
                *work = SurfaceWork::Queued;
                false
            }
            SurfaceWork::Queued | SurfaceWork::Claimed => false,
        }
    }

    fn finish_lift(&self) -> bool {
        let mut work = self.work.lock();
        match *work {
            SurfaceWork::WaitingForLift => {
                *work = SurfaceWork::Idle;
                false
            }
            SurfaceWork::Queued => {
                *work = SurfaceWork::Claimed;
                self.pipeline.get().is_none()
            }
            SurfaceWork::Idle | SurfaceWork::Claimed => false,
        }
    }
}

/// A live target can take the pipeline slots before either private draw
/// finishes. Workers never hold a window or its live textures.
pub(crate) struct Warmup {
    format: gpu::TextureFormat,
    software: bool,
    lifted: Option<PipelineSlot>,
    surface: Option<Arc<SurfaceSlot>>,
    prepared: OnceLock<GlassTarget>,
}

impl Warmup {
    pub(crate) fn new(
        format: gpu::TextureFormat,
        software: bool,
        kinds: gpui::GlassPreparation,
    ) -> Self {
        let lift = kinds.contains(gpui::GlassPreparation::LIFTED);
        let surface = software.then(|| {
            let work = if !lift {
                SurfaceWork::Claimed
            } else if kinds.contains(gpui::GlassPreparation::SURFACE) {
                SurfaceWork::Queued
            } else {
                SurfaceWork::WaitingForLift
            };
            Arc::new(SurfaceSlot {
                work: Mutex::new(work),
                ..Default::default()
            })
        });
        Self {
            format,
            software,
            lifted: (software && lift).then(PipelineSlot::default),
            surface,
            prepared: OnceLock::new(),
        }
    }

    /// Ordinary and general shaders already support a switch. Only a window
    /// that prepared just the lifted variant can need another pipeline.
    pub(crate) fn additional_surface(
        format: gpu::TextureFormat,
        pending: Option<&Self>,
        live: Option<&GlassTarget>,
    ) -> Option<Self> {
        let slot = if let Some(target) = live {
            if target.snapshot.format() != format || target.lens.get().is_some() {
                return None;
            }
            target.ordinary.as_ref()?
        } else {
            pending.filter(|p| p.format == format)?.surface.as_ref()?
        };
        slot.request().then(|| Self {
            format,
            software: true,
            lifted: None,
            surface: Some(slot.clone()),
            prepared: OnceLock::new(),
        })
    }

    pub(crate) fn share_pipelines(&self, target: &mut GlassTarget) {
        if self.format != target.snapshot.format() {
            return;
        }
        if let Some(slot) = &self.lifted {
            target.lifted = Some(slot.clone());
        }
        if let (Some(slot), Some(ordinary)) = (&self.surface, &mut target.ordinary) {
            *ordinary = slot.clone();
        }
    }

    pub(crate) fn ready(&self) -> Option<&GlassTarget> {
        self.prepared.get()
    }

    pub(crate) fn prepare(&self, device: &gpu::Device, queue: &gpu::Queue) -> &GlassTarget {
        self.prepared.get_or_init(|| {
            let mut target =
                GlassTarget::new(device, (16, 16), self.format, false, self.software, None);
            self.share_pipelines(&mut target);
            if let Some(slot) = &self.lifted
                && let Some((shared, _)) =
                    include_str!("shaders/glass.wgsl").split_once("@fragment fn fragment(")
            {
                slot.get_or_init(|| {
                    let source = [shared, include_str!("shaders/lifted.wgsl")].concat();
                    lens_pipeline(device, self.format, &source)
                });
            }
            // Hardware uses the general shader. Only software has two variants.
            target.submit_probe(device, queue, self.lifted.is_some() || !self.software);
            target
        })
    }

    pub(crate) fn prepare_remaining(&self, device: &gpu::Device, queue: &gpu::Queue) -> bool {
        if self.lifted.is_some()
            && let Some(target) = self.ready()
            && let Some(slot) = &self.surface
            && slot.finish_lift()
        {
            target.submit_probe(device, queue, false);
            return true;
        }
        false
    }
}

// Queue writes run before the next submission. Every draw in that
// submission needs a distinct uniform range, even across paint boundaries.
const PAGE_SLOTS: usize = 32;
const MATERIAL_BYTES: usize = std::mem::size_of::<[f32; 28]>();

struct MaterialPage {
    buffer: gpu::Buffer,
    stride: usize,
    bytes: Vec<u8>,
    bindings: Vec<Option<(gpu::RenderPipeline, gpu::BindGroup)>>,
}

impl MaterialPage {
    fn new(device: &gpu::Device) -> Self {
        let alignment = device.limits().min_uniform_buffer_offset_alignment.max(1) as usize;
        let stride = MATERIAL_BYTES.next_multiple_of(alignment);
        let size = stride * PAGE_SLOTS;
        Self {
            buffer: device.create_buffer(&gpu::BufferDescriptor {
                label: Some("glass materials"),
                size: size as u64,
                usage: gpu::BufferUsages::UNIFORM | gpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            stride,
            bytes: vec![0; size],
            bindings: vec![None; PAGE_SLOTS],
        }
    }
}

pub(crate) struct GlassTarget {
    // Never retain a surface view across frames. Only the fallback owns a scene.
    intermediate: Option<(gpu::TextureView, gpu::BindGroup)>,
    snapshot: gpu::Texture,
    snapshot_view: gpu::TextureView,
    materials: Vec<MaterialPage>,
    sampler: gpu::Sampler,
    mips: Vec<(gpu::BindGroup, gpu::TextureView)>,
    copy: gpu::RenderPipeline,
    // Software renderers prepare the requested single-lens variant. Keep
    // the general pipeline lazy and share compiled pipelines across resizes.
    lens: PipelineSlot,
    lifted: Option<PipelineSlot>,
    ordinary: Option<Arc<SurfaceSlot>>,
}

fn pipeline(
    device: &gpu::Device,
    name: &str,
    source: &str,
    format: gpu::TextureFormat,
    blend: Option<gpu::BlendState>,
    constants: &[(&str, f64)],
) -> gpu::RenderPipeline {
    let shader = device.create_shader_module(gpu::ShaderModuleDescriptor {
        label: Some(name),
        source: gpu::ShaderSource::Wgsl(source.into()),
    });
    device.create_render_pipeline(&gpu::RenderPipelineDescriptor {
        label: Some(name),
        layout: None,
        vertex: gpu::VertexState {
            module: &shader,
            entry_point: Some("vertex"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(gpu::FragmentState {
            module: &shader,
            entry_point: Some("fragment"),
            targets: &[Some(gpu::ColorTargetState {
                format,
                blend,
                write_mask: gpu::ColorWrites::ALL,
            })],
            compilation_options: gpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn group(
    device: &gpu::Device,
    pipeline: &gpu::RenderPipeline,
    view: &gpu::TextureView,
    sampler: &gpu::Sampler,
    material: Option<gpu::BufferBinding<'_>>,
) -> gpu::BindGroup {
    let mut entries = vec![
        gpu::BindGroupEntry {
            binding: 0,
            resource: gpu::BindingResource::TextureView(view),
        },
        gpu::BindGroupEntry {
            binding: 1,
            resource: gpu::BindingResource::Sampler(sampler),
        },
    ];
    if let Some(buffer) = material {
        entries.push(gpu::BindGroupEntry {
            binding: 2,
            resource: gpu::BindingResource::Buffer(buffer),
        });
    }
    device.create_bind_group(&gpu::BindGroupDescriptor {
        label: Some("glass input"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    })
}

fn pass<'a>(
    encoder: &'a mut gpu::CommandEncoder,
    view: &gpu::TextureView,
    load: gpu::LoadOp<gpu::Color>,
) -> gpu::RenderPass<'a> {
    encoder.begin_render_pass(&gpu::RenderPassDescriptor {
        label: Some("glass composite"),
        color_attachments: &[Some(gpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: gpu::Operations {
                load,
                store: gpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}

fn surface_shader(ordinary: bool) -> std::borrow::Cow<'static, str> {
    let general = include_str!("shaders/glass.wgsl");
    if ordinary && let Some((shared, _)) = general.split_once("@fragment fn fragment(") {
        std::borrow::Cow::Owned([shared, include_str!("shaders/ordinary.wgsl")].concat())
    } else {
        std::borrow::Cow::Borrowed(general)
    }
}

fn lens_pipeline(
    device: &gpu::Device,
    format: gpu::TextureFormat,
    source: &str,
) -> gpu::RenderPipeline {
    let alpha = gpu::BlendComponent {
        src_factor: gpu::BlendFactor::Constant,
        dst_factor: gpu::BlendFactor::OneMinusConstant,
        operation: gpu::BlendOperation::Add,
    };
    pipeline(
        device,
        "liquid glass",
        source,
        format,
        Some(gpu::BlendState {
            color: alpha,
            alpha,
        }),
        &[],
    )
}

fn standalone(lens: &GlassBackdrop) -> bool {
    !lens.button
        && !lens.inactive
        && lens.members <= 1
        && lens.center_offset == 0.
        && lens.diameters == [0.; 3]
}

impl GlassTarget {
    pub(crate) fn ordinary_scene(lenses: &[GlassBackdrop]) -> bool {
        lenses.iter().all(standalone)
    }

    pub(crate) fn matches(
        &self,
        (width, height): (u32, u32),
        format: gpu::TextureFormat,
        direct: bool,
    ) -> bool {
        self.snapshot.width() == width.max(1)
            && self.snapshot.height() == height.max(1)
            && self.snapshot.format() == format
            && self.intermediate.is_none() == direct
    }

    pub(crate) fn new(
        device: &gpu::Device,
        (width, height): (u32, u32),
        format: gpu::TextureFormat,
        direct: bool,
        allow_ordinary: bool,
        previous: Option<&Self>,
    ) -> Self {
        let width = width.max(1);
        let height = height.max(1);
        let levels = (width.max(height).ilog2() + 1).min(MAX_LEVELS as u32);
        let texture = |label, mip_level_count, extra| {
            device.create_texture(&gpu::TextureDescriptor {
                label: Some(label),
                size: gpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count,
                sample_count: 1,
                dimension: gpu::TextureDimension::D2,
                format,
                usage: gpu::TextureUsages::RENDER_ATTACHMENT
                    | gpu::TextureUsages::TEXTURE_BINDING
                    | extra,
                texture_binding_view_dimension: None,
                view_formats: &[],
            })
        };
        let snapshot = texture("glass backdrop", levels, gpu::TextureUsages::COPY_DST);
        let snapshot_view = snapshot.create_view(&Default::default());
        let sampler = device.create_sampler(&gpu::SamplerDescriptor {
            mag_filter: gpu::FilterMode::Linear,
            min_filter: gpu::FilterMode::Linear,
            mipmap_filter: gpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        // The render pipelines depend on format, not resolution or copy strategy.
        let (copy, lens, lifted, ordinary) =
            if let Some(old) = previous.filter(|g| g.snapshot.format() == format) {
                (
                    old.copy.clone(),
                    old.lens.clone(),
                    old.lifted.clone(),
                    old.ordinary
                        .as_ref()
                        .filter(|cell| allow_ordinary || cell.pipeline.get().is_some())
                        .cloned(),
                )
            } else {
                let copy = pipeline(
                    device,
                    "glass mip and present",
                    include_str!("shaders/copy.wgsl"),
                    format,
                    None,
                    &[],
                );
                let lens = Arc::default();
                (
                    copy,
                    lens,
                    None,
                    allow_ordinary.then(Arc::default),
                )
            };
        let intermediate = (!direct).then(|| {
            let color = texture("glass scene", 1, gpu::TextureUsages::COPY_SRC);
            let view = color.create_view(&Default::default());
            let present = group(device, &copy, &view, &sampler, None);
            (view, present)
        });
        let mip = |level| {
            snapshot.create_view(&gpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let mips = (1..levels)
            .map(|level| {
                (
                    group(device, &copy, &mip(level - 1), &sampler, None),
                    mip(level),
                )
            })
            .collect();
        Self {
            intermediate,
            snapshot,
            snapshot_view,
            materials: Vec::new(),
            sampler,
            mips,
            copy,
            lens,
            lifted,
            ordinary,
        }
    }

    // Some Vulkan drivers defer compilation to the first actual draw. Use
    // the worker's private 16 px scene (all five mip levels), never a surface.
    fn submit_probe(&self, device: &gpu::Device, queue: &gpu::Queue, lifted: bool) {
        let Some((scene, _)) = &self.intermediate else {
            return;
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        drop(pass(
            &mut encoder,
            scene,
            gpu::LoadOp::Clear(gpu::Color::TRANSPARENT),
        ));
        let bounds = gpui::Bounds::new(
            Default::default(),
            gpui::size(gpui::ScaledPixels(16.), gpui::ScaledPixels(16.)),
        );
        self.draw(
            device,
            &mut encoder,
            scene,
            &GlassBackdrop {
                order: 0,
                bounds,
                content_mask: gpui::ContentMask { bounds },
                viewport: bounds,
                radius: 8.,
                scale: 1.,
                bend: if lifted { -3. } else { 3. },
                // Warm the downsample pipeline too, even when the first
                // visible control only needs the base level.
                frost: 16.,
                strength: 0.5,
                brightness: 0.,
                finish: Default::default(),
                group_edge: Default::default(),
                center_offset: 0.,
                spacing: 0.,
                members: 1,
                vertical: false,
                diameters: [0.; 3],
                button: false,
                dark: false,
                increased_contrast: 0,
                inactive: false,
                opacity: 1.,
            },
        );
        let commands = encoder.finish();
        let _ = queue.submit([commands]);
    }

    pub(crate) fn target<'a>(&'a self, frame: &'a gpu::TextureView) -> &'a gpu::TextureView {
        self.intermediate.as_ref().map_or(frame, |(view, _)| view)
    }

    // The background warmup is a single, isolated draw. Its uniform
    // must never write into the live window's queued materials.
    pub(crate) fn draw(
        &self,
        device: &gpu::Device,
        encoder: &mut gpu::CommandEncoder,
        scene: &gpu::TextureView,
        lens: &GlassBackdrop,
    ) {
        let params = material(lens);
        let sample = sampling::Lens::from(&params);
        let last = self.mips.len().min(sample.sampled_mip() as usize);
        let regions = backdrop_regions(sample, self.snapshot.width(), self.snapshot.height(), last);
        self.draw_regions(device, encoder, scene, lens, &params, &regions[..=last]);
    }

    fn draw_regions(
        &self,
        device: &gpu::Device,
        encoder: &mut gpu::CommandEncoder,
        scene: &gpu::TextureView,
        lens: &GlassBackdrop,
        params: &[f32; 28],
        regions: &[Region],
    ) {
        let buffer = device.create_buffer_init(&gpu::util::BufferInitDescriptor {
            label: Some("glass material"),
            contents: bytemuck::cast_slice(params),
            usage: gpu::BufferUsages::UNIFORM,
        });
        let selected = self.select_pipeline(device, lens);
        let group = group(
            device,
            selected,
            &self.snapshot_view,
            &self.sampler,
            Some(buffer.as_entire_buffer_binding()),
        );
        self.encode(encoder, scene, lens, regions, selected, &group);
    }

    fn select_pipeline(&self, device: &gpu::Device, lens: &GlassBackdrop) -> &gpu::RenderPipeline {
        let standalone = standalone(lens);
        if let Some(lifted) = self.lifted.as_ref().and_then(|slot| slot.get())
            && standalone
            && !lens.vertical
            && lens.bend < 0.
        {
            lifted
        } else {
            // Reuse a previously built general pipeline if this is the first ordinary surface.
            let ordinary = self
                .ordinary
                .as_ref()
                .map(|slot| &slot.pipeline)
                .filter(|cell| standalone && (cell.get().is_some() || self.lens.get().is_none()));
            ordinary.unwrap_or(&self.lens).get_or_init(|| {
                let source = surface_shader(ordinary.is_some());
                lens_pipeline(device, self.snapshot.format(), &source)
            })
        }
    }

    // Keep uploads per page rather than per draw. Compare packed uniforms
    // exactly, including finish, appearance, group settings and fractional motion.
    pub(crate) fn prepare_materials(
        &mut self,
        device: &gpu::Device,
        queue: &gpu::Queue,
        lenses: &[GlassBackdrop],
    ) -> usize {
        let mut uploaded = 0;
        self.materials.truncate(lenses.len().div_ceil(PAGE_SLOTS));
        for (index, chunk) in lenses.chunks(PAGE_SLOTS).enumerate() {
            if index == self.materials.len() {
                self.materials.push(MaterialPage::new(device));
            }
            let mut dirty = self.materials[index].bytes.len()..0;
            for (slot, lens) in chunk.iter().enumerate() {
                let page = &self.materials[index];
                let offset = slot * page.stride;
                let pipeline = self.select_pipeline(device, lens);
                // Implicit layouts belong to one pipeline. An ordinary surface
                // can become a button or a lifted switch at the very same index.
                if page.bindings[slot]
                    .as_ref()
                    .is_none_or(|(p, _)| p != pipeline)
                {
                    let binding = group(
                        device,
                        pipeline,
                        &self.snapshot_view,
                        &self.sampler,
                        Some(gpu::BufferBinding {
                            buffer: &page.buffer,
                            offset: offset as u64,
                            size: gpu::BufferSize::new(MATERIAL_BYTES as u64),
                        }),
                    );
                    self.materials[index].bindings[slot] = Some((pipeline.clone(), binding));
                }
                let page = &mut self.materials[index];
                let range = offset..offset + MATERIAL_BYTES;
                let params = material(lens);
                let bytes = bytemuck::bytes_of(&params);
                if &page.bytes[range.clone()] != bytes {
                    dirty.start = dirty.start.min(range.start);
                    dirty.end = range.end;
                    page.bytes[range].copy_from_slice(bytes);
                }
            }
            if !dirty.is_empty() {
                let page = &self.materials[index];
                uploaded += dirty.len();
                queue.write_buffer(&page.buffer, dirty.start as u64, &page.bytes[dirty]);
            }
        }
        uploaded
    }

    pub(crate) fn draw_prepared_batch(
        &self,
        encoder: &mut gpu::CommandEncoder,
        scene: &gpu::TextureView,
        range: std::ops::Range<usize>,
        backdrops: &[GlassBackdrop],
    ) {
        if range.is_empty() {
            return;
        }
        if range.len() == 1 {
            let index = range.start;
            if let Some(lens) = backdrops.get(index) {
                self.draw_prepared(encoder, scene, index, lens);
            }
            return;
        }
        let viewport = [self.snapshot.width(), self.snapshot.height()];
        let mut chunk_start = range.start;
        while chunk_start < range.end {
            let chunk_end = (chunk_start + sampling::WINDOW).min(range.end);
            let mut sample_lenses = [sampling::Lens {
                bounds: [0.; 4],
                scale: 1.,
                bend: 0.,
                frost: 0.,
                strength: 0.,
                radius: 0.,
                flags: 0,
                single: true,
                active: true,
                shadow: false,
            }; sampling::WINDOW];
            let count = chunk_end - chunk_start;
            for (offset, global_index) in (chunk_start..chunk_end).enumerate() {
                let Some(page) = self.materials.get(global_index / PAGE_SLOTS) else {
                    continue;
                };
                let slot = global_index % PAGE_SLOTS;
                let slot_offset = slot * page.stride;
                if let Some(bytes) = page.bytes.get(slot_offset..slot_offset + MATERIAL_BYTES) {
                    let params: [f32; 28] = bytemuck::pod_read_unaligned(bytes);
                    sample_lenses[offset] = sampling::Lens::from(&params);
                }
            }
            for pass in sampling::plan(viewport, sample_lenses[..count].iter().copied()) {
                let last = if pass.needs_mips {
                    pass.indices()
                        .map(|i| sample_lenses[i].sampled_mip() as usize)
                        .max()
                        .unwrap_or(0)
                        .min(self.mips.len())
                } else {
                    0
                };
                let regions = pass_regions(pass.copy, viewport[0], viewport[1], last);
                self.snapshot_and_mips(encoder, scene, &regions[..=last]);
                for local_index in pass.indices() {
                    let global_index = chunk_start + local_index;
                    let Some(lens) = backdrops.get(global_index) else {
                        continue;
                    };
                    let Some(page) = self.materials.get(global_index / PAGE_SLOTS) else {
                        continue;
                    };
                    let slot = global_index % PAGE_SLOTS;
                    let Some((pipeline, binding)) =
                        page.bindings.get(slot).and_then(|b| b.as_ref())
                    else {
                        continue;
                    };
                    self.composite_lens(encoder, scene, lens, pipeline, binding);
                }
            }
            chunk_start = chunk_end;
        }
    }

    pub(crate) fn draw_prepared(
        &self,
        encoder: &mut gpu::CommandEncoder,
        scene: &gpu::TextureView,
        index: usize,
        lens: &GlassBackdrop,
    ) {
        let Some(page) = self.materials.get(index / PAGE_SLOTS) else {
            return;
        };
        let slot = index % PAGE_SLOTS;
        let Some((pipeline, binding)) = page.bindings.get(slot).and_then(|b| b.as_ref()) else {
            return;
        };
        let offset = slot * page.stride;
        let Some(bytes) = page.bytes.get(offset..offset + MATERIAL_BYTES) else {
            return;
        };
        let params: [f32; 28] = bytemuck::pod_read_unaligned(bytes);
        let sample = sampling::Lens::from(&params);
        let last = self.mips.len().min(sample.sampled_mip() as usize);
        let regions = backdrop_regions(sample, self.snapshot.width(), self.snapshot.height(), last);
        self.encode(encoder, scene, lens, &regions[..=last], pipeline, binding);
    }

    fn snapshot_and_mips(
        &self,
        encoder: &mut gpu::CommandEncoder,
        scene: &gpu::TextureView,
        regions: &[Region],
    ) {
        let Some(&r) = regions.first() else {
            return;
        };
        if r.right <= r.x || r.bottom <= r.y {
            return;
        }
        let origin = gpu::Origin3d {
            x: r.x,
            y: r.y,
            z: 0,
        };
        encoder.copy_texture_to_texture(
            gpu::TexelCopyTextureInfo {
                origin,
                ..scene.texture().as_image_copy()
            },
            gpu::TexelCopyTextureInfo {
                origin,
                ..self.snapshot.as_image_copy()
            },
            gpu::Extent3d {
                width: r.right - r.x,
                height: r.bottom - r.y,
                depth_or_array_layers: 1,
            },
        );
        for (index, ((source, target), r)) in self.mips.iter().zip(&regions[1..]).enumerate() {
            if r.right <= r.x || r.bottom <= r.y {
                continue;
            }
            let full = r.x == 0
                && r.y == 0
                && r.right == (self.snapshot.width() >> (index + 1)).max(1)
                && r.bottom == (self.snapshot.height() >> (index + 1)).max(1);
            let load = if full {
                gpu::LoadOp::Clear(gpu::Color::TRANSPARENT)
            } else {
                gpu::LoadOp::Load
            };
            let mut pass = pass(encoder, target, load);
            if !full {
                pass.set_scissor_rect(r.x, r.y, r.right - r.x, r.bottom - r.y);
            }
            pass.set_pipeline(&self.copy);
            pass.set_bind_group(0, source, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    fn composite_lens(
        &self,
        encoder: &mut gpu::CommandEncoder,
        scene: &gpu::TextureView,
        lens: &GlassBackdrop,
        selected: &gpu::RenderPipeline,
        group: &gpu::BindGroup,
    ) {
        let paint = lens.bounds.dilate(gpui::ScaledPixels(paint_outset(lens)));
        let rect = paint.intersect(&lens.content_mask.bounds);
        let x = rect.origin.x.0.floor().max(0.) as u32;
        let y = rect.origin.y.0.floor().max(0.) as u32;
        let right = (rect.right().0.ceil().max(0.) as u32).min(self.snapshot.width());
        let bottom = (rect.bottom().0.ceil().max(0.) as u32).min(self.snapshot.height());
        if right <= x || bottom <= y {
            return;
        }
        let mut pass = pass(encoder, scene, gpu::LoadOp::Load);
        pass.set_pipeline(selected);
        let a = f64::from(lens.opacity.clamp(0.0, 1.0));
        pass.set_blend_constant(gpu::Color {
            r: a,
            g: a,
            b: a,
            a,
        });
        pass.set_scissor_rect(x, y, right - x, bottom - y);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }

    fn encode(
        &self,
        encoder: &mut gpu::CommandEncoder,
        scene: &gpu::TextureView,
        lens: &GlassBackdrop,
        regions: &[Region],
        selected: &gpu::RenderPipeline,
        group: &gpu::BindGroup,
    ) {
        // Match the Metal raster extent while keeping the original lens and clip.
        let paint = lens.bounds.dilate(gpui::ScaledPixels(paint_outset(lens)));
        let rect = paint.intersect(&lens.content_mask.bounds);
        let x = rect.origin.x.0.floor().max(0.) as u32;
        let y = rect.origin.y.0.floor().max(0.) as u32;
        let right = (rect.right().0.ceil().max(0.) as u32).min(self.snapshot.width());
        let bottom = (rect.bottom().0.ceil().max(0.) as u32).min(self.snapshot.height());
        if right <= x || bottom <= y {
            return;
        }

        self.snapshot_and_mips(encoder, scene, regions);
        let mut pass = pass(encoder, scene, gpu::LoadOp::Load);
        pass.set_pipeline(selected);
        let a = f64::from(lens.opacity.clamp(0.0, 1.0));
        pass.set_blend_constant(gpu::Color {
            r: a,
            g: a,
            b: a,
            a,
        });
        pass.set_scissor_rect(x, y, right - x, bottom - y);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }

    pub(crate) fn present(&self, encoder: &mut gpu::CommandEncoder, target: &gpu::TextureView) {
        let Some((_, present_group)) = &self.intermediate else {
            return;
        };
        let mut pass = pass(encoder, target, gpu::LoadOp::Clear(gpu::Color::TRANSPARENT));
        pass.set_pipeline(&self.copy);
        pass.set_bind_group(0, present_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
