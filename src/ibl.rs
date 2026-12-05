//! Image-based lighting, done the way production renderers do it: the environment prefiltered
//! with the GGX lobe (one roughness per mip, on the GPU), diffuse light from nine spherical
//! harmonics, and the split-sum table that turns those into energy-correct reflections.

use eframe::egui_wgpu::wgpu;
use glam::{Vec2, Vec3};
use wgpu::util::DeviceExt;

/// Mips of the prefiltered environment: roughness 0, 0.2, 0.4, 0.6, 0.8 and 1.
pub const LEVELS: u32 = 6;
/// The prefiltered environment's width at roughness 0.
const WIDTH: u32 = 512;
/// The split-sum table's size, across N.V and roughness.
pub const LUT: u32 = 32;

fn hammersley(i: u32, n: u32) -> Vec2 {
    Vec2::new(i as f32 / n as f32, i.reverse_bits() as f32 * 2.328_306_4e-10)
}

/// A half vector about +Z drawn from the GGX lobe for roughness `a2` (alpha squared).
fn ggx_half(xi: Vec2, a2: f32) -> Vec3 {
    let phi = std::f32::consts::TAU * xi.x;
    let cos_t = ((1.0 - xi.y) / (1.0 + (a2 - 1.0) * xi.y)).sqrt();
    let sin_t = (1.0 - cos_t * cos_t).max(0.0).sqrt();
    Vec3::new(sin_t * phi.cos(), sin_t * phi.sin(), cos_t)
}

/// The split-sum table: for each N.V (across) and roughness (down), the scale and bias that
/// turn F0 into the specular light a surface reflects, `LUT` square, RGBA16 float (scale in
/// red, bias in green).
pub fn brdf_lut() -> Vec<u8> {
    const SAMPLES: u32 = 512;
    let mut out = Vec::with_capacity((LUT * LUT * 8) as usize);
    for y in 0..LUT {
        let rough = (y as f32 + 0.5) / LUT as f32;
        let a = rough * rough;
        let a2 = a * a;
        let k = a / 2.0;
        for x in 0..LUT {
            let nv = ((x as f32 + 0.5) / LUT as f32).max(1e-3);
            let v = Vec3::new((1.0 - nv * nv).sqrt(), 0.0, nv);
            let (mut sa, mut sb) = (0.0f32, 0.0f32);
            for i in 0..SAMPLES {
                let h = ggx_half(hammersley(i, SAMPLES), a2);
                let l = 2.0 * v.dot(h) * h - v;
                let (nl, nh, vh) = (l.z.max(0.0), h.z.max(0.0), v.dot(h).max(0.0));
                if nl > 0.0 {
                    let g = (nv / (nv * (1.0 - k) + k)) * (nl / (nl * (1.0 - k) + k));
                    let g_vis = g * vh / (nh * nv).max(1e-6);
                    let fc = (1.0 - vh).powi(5);
                    sa += (1.0 - fc) * g_vis;
                    sb += fc * g_vis;
                }
            }
            for v in [sa / SAMPLES as f32, sb / SAMPLES as f32, 0.0, 1.0] {
                out.extend_from_slice(&half::f16::from_f32(v).to_le_bytes());
            }
        }
    }
    out
}

/// The light arriving at a surface from each direction, as nine spherical-harmonic
/// coefficients already convolved with the cosine lobe (divide by pi for a diffuse colour),
/// from an equirectangular image `w` x `h` of linear RGBA floats.
pub fn irradiance_sh(w: u32, h: u32, px: &[f32]) -> [[f32; 4]; 9] {
    let mut sh = [Vec3::ZERO; 9];
    let mut total = 0.0;
    for y in 0..h {
        let theta = (y as f32 + 0.5) / h as f32 * std::f32::consts::PI;
        let (st, ct) = theta.sin_cos();
        // Solid angle of a texel of this row.
        let weight = st;
        for x in 0..w {
            let phi = ((x as f32 + 0.5) / w as f32 - 0.5) * std::f32::consts::TAU;
            let d = Vec3::new(st * phi.cos(), ct, st * phi.sin());
            let i = ((y * w + x) * 4) as usize;
            let c = Vec3::new(px[i], px[i + 1], px[i + 2]).min(Vec3::splat(60000.0)) * weight;
            let basis = sh_basis(d);
            for k in 0..9 {
                sh[k] += c * basis[k];
            }
            total += weight;
        }
    }
    let norm = 4.0 * std::f32::consts::PI / total.max(1e-6);
    // The cosine lobe's convolution, per band (Ramamoorthi and Hanrahan).
    let band = [std::f32::consts::PI, 2.094_395, 2.094_395, 2.094_395, 0.785_398, 0.785_398, 0.785_398, 0.785_398, 0.785_398];
    let mut out = [[0.0; 4]; 9];
    for k in 0..9 {
        let c = sh[k] * norm * band[k];
        out[k] = [c.x, c.y, c.z, 0.0];
    }
    out
}

fn sh_basis(d: Vec3) -> [f32; 9] {
    [
        0.282_095,
        0.488_603 * d.y,
        0.488_603 * d.z,
        0.488_603 * d.x,
        1.092_548 * d.x * d.y,
        1.092_548 * d.y * d.z,
        0.315_392 * (3.0 * d.z * d.z - 1.0),
        1.092_548 * d.x * d.z,
        0.546_274 * (d.x * d.x - d.y * d.y),
    ]
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    roughness: f32,
    src_width: f32,
    src_levels: f32,
    samples: f32,
}

/// The environment (`env`, `src_width` across, `src_levels` mips) prefiltered with the GGX lobe:
/// equirectangular, [`LEVELS`] mips, roughness rising one step per mip.
pub fn prefilter(device: &wgpu::Device, queue: &wgpu::Queue, env: &wgpu::TextureView, src_width: u32, src_levels: u32) -> wgpu::Texture {
    let width = WIDTH.min(src_width.max(8));
    let out = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("prefiltered environment"),
        size: wgpu::Extent3d { width, height: width / 2, depth_or_array_layers: 1 },
        mip_level_count: LEVELS,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("prefilter"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/prefilter.wgsl").into()) });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("prefilter"),
        layout: None,
        module: &shader,
        entry_point: Some("prefilter"),
        compilation_options: Default::default(),
        cache: None,
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("prefilter") });
    for level in 0..LEVELS {
        let params = Params {
            roughness: level as f32 / (LEVELS - 1) as f32,
            src_width: src_width as f32,
            src_levels: src_levels as f32,
            samples: if level == 0 { 1.0 } else { 256.0 },
        };
        let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::bytes_of(&params), usage: wgpu::BufferUsages::UNIFORM });
        let dst = out.create_view(&wgpu::TextureViewDescriptor { base_mip_level: level, mip_level_count: Some(1), ..Default::default() });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(env) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&dst) },
            ],
        });
        let (w, h) = ((width >> level).max(1), (width / 2 >> level).max(1));
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
    }
    queue.submit([enc.finish()]);
    out
}

/// The split-sum table on the GPU.
pub fn lut_texture(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::Texture {
    device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("brdf table"),
            size: wgpu::Extent3d { width: LUT, height: LUT, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &brdf_lut(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_split_sum_table_is_sane() {
        let lut = brdf_lut();
        let at = |x: u32, y: u32, c: usize| half::f16::from_le_bytes([lut[((y * LUT + x) * 8) as usize + c * 2], lut[((y * LUT + x) * 8) as usize + c * 2 + 1]]).to_f32();
        // Smooth, seen head on: nearly all of F0 comes back, and little extra.
        let (a, b) = (at(LUT - 1, 0, 0), at(LUT - 1, 0, 1));
        assert!(a > 0.9 && b < 0.05, "{a} {b}");
        // Rough: less comes back in all (energy lost to single scattering).
        let (a2, b2) = (at(LUT / 2, LUT - 1, 0), at(LUT / 2, LUT - 1, 1));
        assert!(a2 + b2 < a + b && a2 + b2 > 0.3, "{a2} {b2}");
    }

    #[test]
    fn a_uniform_sky_lights_every_way_evenly() {
        // White everywhere: the irradiance is pi from every direction, so a white surface
        // reflects 1.
        let (w, h) = (64, 32);
        let px = vec![1.0f32; (w * h * 4) as usize];
        let sh = irradiance_sh(w, h, &px);
        let e = sh[0][0] * 0.282_095;
        assert!((e / std::f32::consts::PI - 1.0).abs() < 0.02, "{e}");
        assert!(sh[1..].iter().all(|c| c[0].abs() < 0.05), "no direction stands out");
    }
}
