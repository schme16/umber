//! The maps a model file came with, worked into what a texture set holds: the base layer's
//! colour, roughness, metalness, height, glow and opacity, and the normal and occlusion maps
//! that sit under the paint (see [`crate::texset::Imported`]).
//!
//! Everything here is plain CPU work on the pixels, so it can be tested without a GPU.

use std::borrow::Cow;
use std::sync::Arc;

use crate::mesh::{ChannelMap, Image, Material};
use crate::texset::{linear_to_srgb8, srgb8_to_linear};

/// A material's maps at the texture set's size, ready to write into a paint layer.
pub struct Seed {
    /// RGBA8 sRGB: the base colour, with coverage 255 where there is one and 0 where there is none.
    pub color: Vec<u8>,
    /// RGBA16F, little-endian: roughness, metalness, height, glow.
    pub mat: Vec<u8>,
    /// RGBA8: how much of each of those the layer covers.
    pub cov: Vec<u8>,
    /// RGBA8 opacity (red, 255 solid) and its coverage (green), when anything is see-through.
    pub opacity: Option<Vec<u8>>,
    /// Occlusion, one byte a texel, when the file had a map.
    pub ao: Option<Vec<u8>>,
    /// Tangent-space normal, RGBA8, when the file had a map.
    pub normal: Option<Vec<u8>>,
    /// The base colour averaged, for the layer's thumbnail.
    pub swatch: Option<[u8; 3]>,
    pub has_colour: bool,
}

/// How bright full glow is over the surface's colour (see [`crate::export::GLOW_STRENGTH`]).
const GLOW: f32 = crate::export::GLOW_STRENGTH;

/// Images resized to the set once each, however many channels of them are read.
struct Resized {
    size: u32,
    done: Vec<(*const Image, Arc<Image>, Vec<u8>)>,
}

impl Resized {
    fn new(size: u32) -> Self {
        Self { size, done: Vec::new() }
    }

    /// The image's RGBA pixels at the set's size.
    fn rgba<'a>(&'a mut self, image: &'a Arc<Image>) -> Cow<'a, [u8]> {
        if image.width == self.size && image.height == self.size {
            return Cow::Borrowed(&image.rgba);
        }
        let key = Arc::as_ptr(image);
        let at = match self.done.iter().position(|(k, ..)| *k == key) {
            Some(i) => i,
            None => {
                let src = image::RgbaImage::from_raw(image.width, image.height, image.rgba.clone()).expect("image size matches its pixels");
                let out = image::imageops::resize(&src, self.size, self.size, image::imageops::FilterType::Triangle).into_raw();
                self.done.push((key, image.clone(), out));
                self.done.len() - 1
            }
        };
        Cow::Borrowed(&self.done[at].2)
    }

    /// One channel of the image as one byte a texel.
    fn channel(&mut self, map: &ChannelMap) -> Vec<u8> {
        let ch = map.channel.min(3);
        self.rgba(&map.image).chunks_exact(4).map(|p| p[ch]).collect()
    }
}

/// The material's maps at `size`, or `None` when the file brought no texture.
pub fn seed(material: &Material, size: u32) -> Option<Seed> {
    if !material.has_textures() {
        return None;
    }
    let n = (size * size) as usize;
    let mut resized = Resized::new(size);
    let to_linear: Vec<f32> = (0..256).map(|v| srgb8_to_linear(v as u8)).collect();

    // Colour: the texture tinted by the colour factor, else nothing (the fill below shows).
    let factor = material.base_color;
    let tinted = factor[..3].iter().any(|&f| (f - 1.0).abs() > 1e-4);
    let colour_px: Option<Vec<u8>> = material.base_color_texture.as_ref().map(|t| resized.rgba(t).into_owned());
    let mut color = vec![0u8; n * 4];
    let mut swatch = None;
    if let Some(src) = &colour_px {
        let (mut sum, mut count) = ([0u64; 3], 0u64);
        for (i, (out, px)) in color.chunks_exact_mut(4).zip(src.chunks_exact(4)).enumerate() {
            for c in 0..3 {
                out[c] = if tinted { linear_to_srgb8(to_linear[px[c] as usize] * factor[c]) } else { px[c] };
            }
            out[3] = 255;
            if i % 61 == 0 {
                for c in 0..3 {
                    sum[c] += out[c] as u64;
                }
                count += 1;
            }
        }
        let count = count.max(1);
        swatch = Some([0, 1, 2].map(|c| (sum[c] / count) as u8));
    }

    // Material channels: each from its map times the file's factor, covered only where there's a map.
    let rough = material.roughness_texture.as_ref().map(|m| resized.channel(m));
    let metal = material.metallic_texture.as_ref().map(|m| resized.channel(m));
    let height = material.height_texture.as_ref().map(|m| resized.channel(m));
    let glow = material.emissive_texture.as_ref().map(|t| {
        let emission = resized.rgba(t).into_owned();
        // The surface's own colour, which the glow is laid on (the factor where it has no map).
        let base = |i: usize| -> f32 {
            match &colour_px {
                Some(_) => {
                    let p = &color[i * 4..i * 4 + 3];
                    0.2126 * to_linear[p[0] as usize] + 0.7152 * to_linear[p[1] as usize] + 0.0722 * to_linear[p[2] as usize]
                }
                None => 0.2126 * factor[0] + 0.7152 * factor[1] + 0.0722 * factor[2],
            }
        };
        let e = material.emissive;
        emission
            .chunks_exact(4)
            .enumerate()
            .map(|(i, p)| {
                let lum = 0.2126 * to_linear[p[0] as usize] * e[0] + 0.7152 * to_linear[p[1] as usize] * e[1] + 0.0722 * to_linear[p[2] as usize] * e[2];
                (lum / (GLOW * base(i).max(0.04))).clamp(0.0, 1.0)
            })
            .collect::<Vec<f32>>()
    });
    let glow = glow.filter(|g| g.iter().any(|&v| v > 0.004));

    let mut mat = Vec::with_capacity(n * 8);
    let mut cov = Vec::with_capacity(n * 4);
    let f16 = |v: f32| half::f16::from_f32(v).to_le_bytes();
    for i in 0..n {
        let r = rough.as_ref().map_or(material.roughness, |m| m[i] as f32 / 255.0 * material.roughness);
        let me = metal.as_ref().map_or(material.metallic, |m| m[i] as f32 / 255.0 * material.metallic);
        let h = height.as_ref().map_or(0.5, |m| m[i] as f32 / 255.0);
        let g = glow.as_ref().map_or(0.0, |m| m[i]);
        for v in [r, me, h, g] {
            mat.extend_from_slice(&f16(v.clamp(0.0, 1.0)));
        }
        let c = |present: bool| if present { 255 } else { 0 };
        cov.extend_from_slice(&[c(rough.is_some()), c(metal.is_some()), c(height.is_some()), c(glow.is_some())]);
    }

    // Opacity: its map (or the colour's alpha) times the colour factor's alpha, cut at the
    // threshold for a cut-out. Only kept when something is see-through.
    let opacity = material.opacity_texture.as_ref().map(|m| resized.channel(m)).and_then(|alpha| {
        let k = factor[3];
        let alpha: Vec<u8> = alpha
            .into_iter()
            .map(|a| {
                let a = (a as f32 / 255.0 * k).clamp(0.0, 1.0);
                let a = match material.alpha_cutoff {
                    Some(cut) => (a >= cut) as u8 as f32,
                    None => a,
                };
                (a * 255.0).round() as u8
            })
            .collect();
        alpha.iter().any(|&a| a < 250).then(|| alpha.iter().flat_map(|&a| [a, 255, 0, 0]).collect())
    });

    let ao = material.occlusion_texture.as_ref().map(|m| resized.channel(m)).filter(|ao| ao.iter().any(|&a| a < 250));
    let normal = material.normal_texture.as_ref().map(|t| {
        let mut px = resized.rgba(t).into_owned();
        for p in px.chunks_exact_mut(4) {
            p[3] = 255;
        }
        px
    });

    Some(Seed { color, mat, cov, opacity, ao, normal, swatch, has_colour: colour_px.is_some() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, rgba: [u8; 4]) -> Arc<Image> {
        Arc::new(Image { width: w, height: w, rgba: rgba.iter().copied().cycle().take((w * w * 4) as usize).collect() })
    }

    fn f16_at(mat: &[u8], texel: usize, channel: usize) -> f32 {
        let at = texel * 8 + channel * 2;
        half::f16::from_le_bytes([mat[at], mat[at + 1]]).to_f32()
    }

    #[test]
    fn a_material_with_no_textures_seeds_nothing() {
        assert!(seed(&Material::named("plain"), 4).is_none());
    }

    #[test]
    fn a_packed_map_gives_roughness_and_metalness_from_its_channels() {
        let packed = solid(2, [255, 51, 204, 255]); // occlusion, roughness 0.2, metalness 0.8
        let mut m = Material::named("packed");
        m.roughness_texture = Some(ChannelMap { image: packed.clone(), channel: 1 });
        m.metallic_texture = Some(ChannelMap { image: packed.clone(), channel: 2 });
        m.occlusion_texture = Some(ChannelMap { image: packed, channel: 0 });
        m.roughness = 1.0;
        m.metallic = 1.0;
        let s = seed(&m, 4).unwrap();
        assert!((f16_at(&s.mat, 5, 0) - 0.2).abs() < 0.01);
        assert!((f16_at(&s.mat, 5, 1) - 0.8).abs() < 0.01);
        assert_eq!(&s.cov[..4], &[255, 255, 0, 0], "roughness and metalness are covered, height and glow aren't");
        assert!(s.ao.is_none(), "fully open occlusion is no map worth keeping");
        assert!(!s.has_colour);
    }

    #[test]
    fn the_factor_scales_the_map() {
        let mut m = Material::named("scaled");
        m.roughness_texture = Some(ChannelMap { image: solid(4, [200, 200, 200, 255]), channel: 0 });
        m.roughness = 0.5;
        let s = seed(&m, 4).unwrap();
        assert!((f16_at(&s.mat, 0, 0) - 0.39).abs() < 0.01);
    }

    #[test]
    fn maps_of_another_size_are_resampled_to_the_set() {
        let mut m = Material::named("big");
        m.height_texture = Some(ChannelMap { image: solid(8, [255, 255, 255, 255]), channel: 0 });
        m.normal_texture = Some(solid(2, [128, 128, 255, 7]));
        let s = seed(&m, 4).unwrap();
        assert_eq!(s.mat.len(), 4 * 4 * 8);
        assert!((f16_at(&s.mat, 3, 2) - 1.0).abs() < 0.01);
        let normal = s.normal.unwrap();
        assert_eq!(normal.len(), 4 * 4 * 4);
        assert_eq!(&normal[..4], &[128, 128, 255, 255], "alpha is dropped");
    }

    #[test]
    fn a_cut_out_keeps_only_what_is_above_its_threshold() {
        let row = vec![255, 0, 0, 255, 255, 0, 0, 40];
        let mut m = Material::named("leaf");
        let image = Arc::new(Image { width: 2, height: 2, rgba: [row.clone(), row].concat() });
        m.base_color_texture = Some(image.clone());
        m.opacity_texture = Some(ChannelMap { image, channel: 3 });
        m.alpha_cutoff = Some(0.5);
        let s = seed(&m, 2).unwrap();
        let o = s.opacity.expect("something is see-through");
        assert_eq!((o[0], o[4]), (255, 0));
        assert_eq!(o[1], 255, "its coverage");
    }

    #[test]
    fn an_opaque_alpha_channel_is_no_opacity() {
        let image = solid(2, [10, 20, 30, 255]);
        let mut m = Material::named("opaque");
        m.base_color_texture = Some(image.clone());
        m.opacity_texture = Some(ChannelMap { image, channel: 3 });
        assert!(seed(&m, 2).unwrap().opacity.is_none());
    }

    #[test]
    fn a_colour_factor_tints_the_colour_and_covers_it() {
        let mut m = Material::named("tint");
        m.base_color_texture = Some(solid(2, [255, 255, 255, 255]));
        m.base_color = [0.5, 1.0, 1.0, 1.0];
        let s = seed(&m, 2).unwrap();
        assert_eq!(s.color[3], 255);
        assert_eq!(s.color[1], 255);
        assert!(s.color[0] > 180 && s.color[0] < 200, "half in linear light is {} in sRGB", s.color[0]);
        assert!(s.swatch.is_some());
    }

    #[test]
    fn glow_follows_how_bright_the_emissive_map_is_over_the_colour() {
        let mut m = Material::named("lamp");
        m.base_color_texture = Some(solid(2, [255, 255, 255, 255]));
        m.emissive_texture = Some(solid(2, [255, 255, 255, 255]));
        m.emissive = [1.0; 3];
        let s = seed(&m, 2).unwrap();
        // White light over a white surface at full glow is twice the colour; one unit is half.
        assert!((f16_at(&s.mat, 0, 3) - 0.5).abs() < 0.01);
        assert_eq!(s.cov[3], 255);
        m.emissive_texture = Some(solid(2, [0, 0, 0, 255]));
        let dark = seed(&m, 2).unwrap();
        assert_eq!(dark.cov[3], 0, "a black emissive map is no glow");
    }

    #[test]
    fn a_bump_map_is_told_from_a_normal_map() {
        assert!(crate::mesh::looks_like_normal_map(&solid(4, [128, 128, 255, 255])));
        assert!(!crate::mesh::looks_like_normal_map(&solid(4, [90, 90, 90, 255])));
        assert!(!crate::mesh::looks_like_normal_map(&solid(4, [255, 255, 255, 255])));
    }
}
