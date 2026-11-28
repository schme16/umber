//! Merge Down and Flatten Folder: two paint layers put together as one that looks as the two
//! did, with each channel's coverage kept so it still blends with what's under it (see
//! `shaders/merge.wgsl`). A fill layer goes in as paint laid solid across the channels it sets.

use std::rc::Rc;

use eframe::egui_wgpu::wgpu;

use crate::texset::{self, Layer, LayerKind, Mask, PaintPixels};

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct SideGpu {
    fill_color: [f32; 4],
    fill_mat: [f32; 4],
    channels: [f32; 4],
    adjust: [f32; 4],
    levels: [f32; 4],
    opacity: f32,
    mask_invert: u32,
    kind: u32,
    extras: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct ParamsGpu {
    lower: SideGpu,
    upper: SideGpu,
    mode: u32,
    trans: u32,
    _pad: [u32; 2],
}

fn side(layer: Option<&Layer>) -> SideGpu {
    let Some(l) = layer else { return SideGpu { levels: [0.0, 1.0, 1.0, 0.0], adjust: [0.0, 1.0, 0.0, 1.0], ..Default::default() } };
    let mut s = SideGpu {
        adjust: [l.adjust.hue, l.adjust.saturation, l.adjust.brightness, l.adjust.contrast],
        levels: [l.adjust.shadows, l.adjust.highlights.max(l.adjust.shadows + 0.01), l.adjust.midtones, 0.0],
        opacity: l.opacity.clamp(0.0, 1.0),
        mask_invert: l.mask_invert as u32,
        extras: l.pixels.as_ref().is_some_and(|p| p.extras().is_some()) as u32,
        ..Default::default()
    };
    match &l.kind {
        LayerKind::Paint => s.kind = 1,
        LayerKind::Fill(f) => {
            s.kind = 2;
            s.fill_color = [f.colour.r() as f32 / 255.0, f.colour.g() as f32 / 255.0, f.colour.b() as f32 / 255.0, 0.0];
            s.fill_mat = [f.rough, f.metal, f.height, 0.0];
            let c = |b: bool| if b { 1.0 } else { 0.0 };
            s.channels = [c(f.channels.colour), c(f.channels.rough), c(f.channels.metal), c(f.channels.height)];
        }
        LayerKind::Folder | LayerKind::Filter(_) => s.kind = 0,
    }
    s
}

struct Pipelines {
    base: wgpu::ComputePipeline,
    extras: wgpu::ComputePipeline,
}

fn pipelines(device: &wgpu::Device) -> Rc<Pipelines> {
    thread_local! {
        static KEPT: std::cell::RefCell<Vec<(wgpu::Device, Rc<Pipelines>)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    if let Some(p) = KEPT.with(|k| k.borrow().iter().find(|(d, _)| d == device).map(|(_, p)| p.clone())) {
        return p;
    }
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("merge layers"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/merge.wgsl").into()) });
    let make = |entry: &str| {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(entry), layout: None, module: &module, entry_point: Some(entry), compilation_options: Default::default(), cache: None })
    };
    let made = Rc::new(Pipelines { base: make("merge_base"), extras: make("merge_extras") });
    KEPT.with(|k| k.borrow_mut().push((device.clone(), made.clone())));
    made
}

/// Why `lower` and `upper` can't be put together, in words for a tooltip.
pub fn blocker(lower: &Layer, upper: &Layer) -> Option<&'static str> {
    let plain = |l: &Layer| matches!(l.kind, LayerKind::Paint | LayerKind::Fill(_));
    if upper.is_folder() || lower.is_folder() {
        return Some("A folder can't be merged into a layer: Flatten folder makes it one layer");
    }
    if upper.filter_settings().is_some() || lower.filter_settings().is_some() {
        return Some("A filter layer changes the layers under it, so it can't become paint");
    }
    if !plain(lower) || !plain(upper) {
        return Some("Only paint and fill layers merge");
    }
    if upper.in_folder != lower.in_folder {
        return Some("The layer below is in a different folder");
    }
    if !upper.visible || !lower.visible {
        return Some("Show both layers first: hidden ones don't merge");
    }
    if upper.follows.is_some() || lower.follows.is_some() {
        return Some("A mask that follows the paint under it reads the layers below, so it can't be baked in");
    }
    None
}

/// What would stop `folder`'s layers becoming one, in words for a tooltip.
pub fn flatten_blocker(layers: &[Layer], folder: usize) -> Option<&'static str> {
    if !layers.get(folder).is_some_and(|l| l.is_folder()) {
        return Some("Select a folder");
    }
    let members: Vec<&Layer> = layers[texset::folder_members(layers, folder)].iter().filter(|l| l.visible && l.opacity > 0.0).collect();
    if members.is_empty() {
        return Some("The folder has no layers showing");
    }
    if members.iter().any(|l| l.filter_settings().is_some()) {
        return Some("A filter layer changes the layers under it, so the folder can't become one layer");
    }
    if members.iter().any(|l| l.follows.is_some()) {
        return Some("A mask that follows the paint under it reads the layers below, so it can't be baked in");
    }
    None
}

/// `lower` with `upper` blended over it, as paint at `size`. `upper` of `None` just bakes
/// `lower`'s opacity, mask and colour adjustments into its coverage.
pub fn merged(device: &wgpu::Device, queue: &wgpu::Queue, size: u32, lower: &Layer, upper: Option<&Layer>) -> PaintPixels {
    let pipes = pipelines(device);
    let out = PaintPixels::new(device, size);
    let stand_in = PaintPixels::new(device, 1);
    let white = Mask::white(device, queue, 1);
    let either = |f: &dyn Fn(&PaintPixels) -> bool| [Some(lower), upper].into_iter().flatten().any(|l| l.pixels.as_ref().is_some_and(|p| f(p)));
    let extras = either(&|p| p.extras().is_some());
    let trans = either(&|p| p.extras().is_some_and(|x| x.trans_used.get()));
    let params = ParamsGpu { lower: side(Some(lower)), upper: side(upper), mode: upper.map_or(0, |u| u.blend as u32), trans: trans as u32, _pad: [0; 2] };
    // Colour, material and coverage written; the further channels a layer may not have yet.
    let uniform = {
        use wgpu::util::DeviceExt;
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("merge params"), contents: bytemuck::bytes_of(&params), usage: wgpu::BufferUsages::UNIFORM })
    };
    // A layer without paint (a fill) is read from 1x1 stand-ins that its kind says to ignore.
    let px = |l: Option<&Layer>| l.and_then(|l| l.pixels.clone());
    let (lp, up) = (px(Some(lower)), px(upper));
    let lp = lp.as_deref().unwrap_or(&stand_in);
    let up = up.as_deref().unwrap_or(&stand_in);
    let mask = |l: Option<&Layer>| l.and_then(|l| l.mask.clone());
    let (lm, um) = (mask(Some(lower)), mask(upper));
    let lmask = lm.as_deref().map_or_else(|| white.view().clone(), |m| m.view().clone());
    let umask = um.as_deref().map_or_else(|| white.view().clone(), |m| m.view().clone());
    let v = |t: &wgpu::Texture| t.create_view(&Default::default());
    let (l_color, l_mat, l_cov) = (v(&lp.color), v(&lp.mat), v(&lp.cov));
    let (u_color, u_mat, u_cov) = (v(&up.color), v(&up.mat), v(&up.cov));
    let (o_color, o_mat, o_cov) = (v(&out.color), v(&out.mat), v(&out.cov));
    let groups = size.div_ceil(8);
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("merge layers") });
    {
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("merge layers"),
            layout: &pipes.base.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&l_color) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&l_mat) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&l_cov) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&lmask) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&u_color) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&u_mat) },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&u_cov) },
                wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(&umask) },
                wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::TextureView(&o_color) },
                wgpu::BindGroupEntry { binding: 10, resource: wgpu::BindingResource::TextureView(&o_mat) },
                wgpu::BindGroupEntry { binding: 11, resource: wgpu::BindingResource::TextureView(&o_cov) },
            ],
        });
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipes.base);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(groups, groups, 1);
    }
    if extras {
        let out_x = out.ensure_extras(device);
        out_x.trans_used.set(trans);
        let stand_x = stand_in.ensure_extras(device);
        let of = |p: &PaintPixels| -> [wgpu::TextureView; 4] {
            let x = p.extras().unwrap_or(stand_x);
            [v(&x.extra), v(&x.effects), v(&x.aniso), v(&x.trans)]
        };
        let (lx, ux) = (of(lp), of(up));
        let ox = [v(&out_x.extra), v(&out_x.effects), v(&out_x.aniso), v(&out_x.trans)];
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&lmask) },
            wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(&umask) },
        ];
        for k in 0..4 {
            entries.push(wgpu::BindGroupEntry { binding: 12 + k as u32, resource: wgpu::BindingResource::TextureView(&lx[k]) });
            entries.push(wgpu::BindGroupEntry { binding: 16 + k as u32, resource: wgpu::BindingResource::TextureView(&ux[k]) });
            entries.push(wgpu::BindGroupEntry { binding: 20 + k as u32, resource: wgpu::BindingResource::TextureView(&ox[k]) });
        }
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("merge extras"), layout: &pipes.extras.get_bind_group_layout(0), entries: &entries });
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipes.extras);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(groups, groups, 1);
    }
    queue.submit([enc.finish()]);
    out
}

/// The layer that merging `upper` down onto `lower` makes: it takes `lower`'s place, name and
/// blend mode, with the opacity and mask of both worked into what it holds.
pub fn merge_down(device: &wgpu::Device, queue: &wgpu::Queue, size: u32, lower: &Layer, upper: &Layer) -> Layer {
    let pixels = merged(device, queue, size, lower, Some(upper));
    let mut out = Layer::paint_from(lower.name.clone(), pixels);
    out.blend = lower.blend;
    out.swatch = upper.swatch.or(lower.swatch).or_else(|| upper.thumb_colour()).or_else(|| lower.thumb_colour());
    out.in_folder = lower.in_folder;
    out.alpha_lock = lower.alpha_lock;
    out
}

/// One paint layer made of everything showing in the folder at `folder`, put together as a
/// folder that blends as one is, then laid with the folder's own blend, opacity and mask.
pub fn flatten(device: &wgpu::Device, queue: &wgpu::Queue, size: u32, layers: &[Layer], folder: usize) -> Option<Layer> {
    if flatten_blocker(layers, folder).is_some() {
        return None;
    }
    let head = &layers[folder];
    let mut members = layers[texset::folder_members(layers, folder)].iter().filter(|l| l.visible && l.opacity > 0.0);
    let first = members.next()?;
    let mut acc = Layer::paint_from(head.name.clone(), merged(device, queue, size, first, None));
    for next in members {
        let pixels = merged(device, queue, size, &acc, Some(next));
        acc = Layer::paint_from(head.name.clone(), pixels);
    }
    acc.blend = if head.blends_alone { head.blend } else { texset::BlendMode::Normal };
    acc.opacity = head.opacity;
    acc.mask = head.mask.clone();
    acc.mask_invert = head.mask_invert;
    acc.adjust = head.adjust;
    acc.visible = head.visible;
    acc.in_folder = false;
    acc.swatch = layers[texset::folder_members(layers, folder)].iter().rev().find_map(|l| l.swatch.or_else(|| l.thumb_colour()));
    Some(acc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texset::tests::{gpu, read_texel};
    use crate::texset::{BlendMode, Channels, Compositor, Fill};
    use egui::Color32;

    const N: u32 = 256;

    /// A paint layer: `rgba(x, y)` for each texel's colour and how solid it is, every material
    /// channel covered where it is.
    fn paint(device: &wgpu::Device, queue: &wgpu::Queue, name: &str, rgba: impl Fn(u32, u32) -> [u8; 4]) -> Layer {
        let layer = Layer::paint(device, name, N);
        let colour: Vec<u8> = (0..N * N).flat_map(|i| rgba(i % N, i / N)).collect();
        let cov: Vec<u8> = colour.chunks_exact(4).flat_map(|p| [p[3]; 4]).collect();
        let px = layer.pixels.as_ref().unwrap();
        px.write_map(queue, 0, &colour);
        px.write_map(queue, 2, &cov);
        layer
    }

    fn base() -> Layer {
        Layer::fill("base", Fill { colour: Color32::from_rgb(40, 60, 90), rough: 0.5, metal: 0.0, height: 0.5, channels: Channels::ALL })
    }

    fn shown(device: &wgpu::Device, queue: &wgpu::Queue, comp: &mut Compositor, layers: Vec<Layer>) -> Vec<[u8; 4]> {
        let mut set = comp.set_with(device, "t".into(), layers, 0, N);
        comp.update(device, queue, &mut set);
        [(64, 64), (200, 64), (64, 200), (200, 200), (128, 128)].map(|(x, y)| read_texel(device, queue, set.output_textures()[0], x, y, 4).try_into().unwrap()).to_vec()
    }

    fn close(a: &[[u8; 4]], b: &[[u8; 4]]) {
        for (i, (x, y)) in a.iter().zip(b).enumerate() {
            for c in 0..3 {
                assert!(x[c].abs_diff(y[c]) <= 3, "texel {i}: {x:?} against {y:?}");
            }
        }
    }

    #[test]
    fn two_layers_merged_look_as_the_two_did() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        // Red on the left half, solid; green on the top half, half solid.
        let mut lower = paint(&device, &queue, "lower", |x, _| if x < 128 { [220, 30, 30, 255] } else { [0; 4] });
        let mut upper = paint(&device, &queue, "upper", |_, y| if y < 128 { [30, 200, 60, 128] } else { [0; 4] });
        // Two layers in one mode (and Normal, which is the same either way round) put together
        // as the two did; a different mode over a layer that isn't there lays down as it is.
        for (mode, lo_opacity, up_opacity) in [(BlendMode::Normal, 1.0, 1.0), (BlendMode::Normal, 0.7, 0.5), (BlendMode::Multiply, 1.0, 0.5), (BlendMode::Screen, 0.8, 0.8)] {
            lower.opacity = lo_opacity;
            upper.opacity = up_opacity;
            upper.blend = mode;
            lower.blend = mode;
            let apart = shown(&device, &queue, &mut comp, vec![base(), lower.clone(), upper.clone()]);
            let merged = merge_down(&device, &queue, N, &lower, &upper);
            assert_eq!(merged.name, "lower");
            let together = shown(&device, &queue, &mut comp, vec![base(), merged]);
            close(&apart, &together);
        }
    }

    #[test]
    fn a_mask_and_a_fill_go_into_the_merge() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut lower = paint(&device, &queue, "lower", |x, _| if x < 160 { [220, 30, 30, 255] } else { [0; 4] });
        // Hide the lower layer's left quarter with a mask.
        let grey: Vec<u8> = (0..N * N).map(|i| if i % N < 64 { 0 } else { 255 }).collect();
        lower.mask = Some(Rc::new(Mask::upload_grey(&device, &queue, N, &grey)));
        let mut fill = Layer::fill("tint", Fill { colour: Color32::from_rgb(250, 220, 40), rough: 0.9, metal: 1.0, height: 0.5, channels: Channels { colour: true, rough: false, metal: false, height: false } });
        fill.opacity = 0.4;
        let apart = shown(&device, &queue, &mut comp, vec![base(), lower.clone(), fill.clone()]);
        let merged = merge_down(&device, &queue, N, &lower, &fill);
        assert!(merged.mask.is_none() && merged.opacity == 1.0, "the mask and opacity are worked in");
        let together = shown(&device, &queue, &mut comp, vec![base(), merged]);
        close(&apart, &together);
    }

    #[test]
    fn a_folder_flattens_to_one_layer_that_looks_the_same() {
        let (device, queue) = gpu();
        let mut comp = Compositor::new(&device, &queue);
        let mut a = paint(&device, &queue, "a", |x, _| if x < 128 { [220, 30, 30, 255] } else { [0; 4] });
        let mut b = paint(&device, &queue, "b", |_, y| if y < 128 { [30, 200, 60, 160] } else { [0; 4] });
        let mut c = paint(&device, &queue, "c", |x, y| if (x + y) % 64 < 32 { [20, 20, 220, 100] } else { [0; 4] });
        for l in [&mut a, &mut b, &mut c] {
            l.in_folder = true;
        }
        b.blend = BlendMode::Multiply;
        let mut folder = Layer::folder("group");
        folder.blends_alone = true;
        folder.opacity = 0.8;
        let stack = vec![base(), a, b, c, folder];
        let apart = shown(&device, &queue, &mut comp, stack.clone());
        let flat = flatten(&device, &queue, N, &stack, 4).expect("flattens");
        assert_eq!(flat.name, "group");
        assert!(!flat.in_folder && flat.opacity == 0.8);
        let together = shown(&device, &queue, &mut comp, vec![base(), flat]);
        close(&apart, &together);
        let mut with_filter = stack;
        with_filter.insert(3, Layer::filter(crate::texset::Filter::new(crate::texset::FilterKind::Blur)));
        with_filter[3].in_folder = true;
        assert!(flatten_blocker(&with_filter, 5).is_some(), "a filter inside stops it");
    }

    #[test]
    fn what_cannot_merge_says_why() {
        let (device, _queue) = gpu();
        let paint = Layer::paint(&device, "p", 16);
        let fill = base();
        let folder = Layer::folder("f");
        let filter = Layer::filter(crate::texset::Filter::new(crate::texset::FilterKind::Blur));
        assert!(blocker(&paint, &fill).is_none());
        assert!(blocker(&paint, &folder).is_some());
        assert!(blocker(&filter, &paint).is_some());
        let mut member = paint.clone();
        member.in_folder = true;
        assert!(blocker(&paint, &member).is_some(), "across a folder's edge");
        let mut hidden = paint.clone();
        hidden.visible = false;
        assert!(blocker(&paint, &hidden).is_some());
    }
}
