//! Custom stage textures: a checked PNG decoder, power-of-two fitting and
//! CMPR mip chains in the stage TPL's storage form.
//!
//! Everything here is untrusted-input safe: sizes are validated against the
//! PNG header before any pixel buffer is reserved, reservations are fallible,
//! and every failure is an [`Error::Asset`], never a panic.

#![allow(clippy::chunks_exact_to_as_chunks)]

use crate::{Error, Result};

/// Largest source side accepted from a PNG (pixels).
pub const MAX_SOURCE_SIDE: u32 = 4096;
/// Smallest fitted side: one CMPR block.
pub const MIN_SIDE: u16 = 8;
/// Default largest fitted side for road and barrier textures.
pub const DEFAULT_MAX_SIDE: u16 = 256;

/// Straight (non-premultiplied) 8-bit RGBA pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn asset(message: impl Into<String>) -> Error {
    Error::Asset(message.into())
}

fn reserve(len: usize, what: &str) -> Result<Vec<u8>> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(len).map_err(|_| asset(format!("cannot allocate {len} bytes for {what}")))?;
    buffer.resize(len, 0);
    Ok(buffer)
}

/// Decode a PNG (any colour type and bit depth, interlaced or not) to RGBA8.
/// Palette and grey images are expanded, `tRNS` becomes alpha and 16-bit
/// channels are reduced to 8. Sides above [`MAX_SOURCE_SIDE`] are refused
/// from the header, before any pixel memory is reserved.
pub fn decode_png(bytes: &[u8]) -> Result<RgbaImage> {
    let mut decoder = png::Decoder::new_with_limits(std::io::Cursor::new(bytes), png::Limits { bytes: 96 << 20 });
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| asset(format!("PNG: {e}")))?;
    let (width, height) = reader.info().size();
    if width == 0 || height == 0 || width > MAX_SOURCE_SIDE || height > MAX_SOURCE_SIDE {
        return Err(asset(format!("PNG is {width}x{height}; each side must be 1..={MAX_SOURCE_SIDE}")));
    }
    let size = reader.output_buffer_size().ok_or_else(|| asset("PNG output size overflows"))?;
    let mut buffer = reserve(size, "PNG pixels")?;
    let frame = reader.next_frame(&mut buffer).map_err(|e| asset(format!("PNG: {e}")))?;
    if frame.bit_depth != png::BitDepth::Eight {
        return Err(asset("PNG did not reduce to 8 bits per channel"));
    }
    let pixels = (width as usize) * (height as usize);
    let mut rgba = reserve(pixels.checked_mul(4).ok_or_else(|| asset("PNG size overflows"))?, "PNG RGBA")?;
    let data = buffer.get(..frame.buffer_size()).ok_or_else(|| asset("PNG frame is shorter than reported"))?;
    let channels = match frame.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err(asset("PNG palette was not expanded")),
    };
    if data.len() != pixels * channels {
        return Err(asset("PNG frame size does not match its dimensions"));
    }
    for (src, dst) in data.chunks_exact(channels).zip(rgba.chunks_exact_mut(4)) {
        dst.copy_from_slice(&match channels {
            1 => [src[0], src[0], src[0], 255],
            2 => [src[0], src[0], src[0], src[1]],
            3 => [src[0], src[1], src[2], 255],
            _ => [src[0], src[1], src[2], src[3]],
        });
    }
    Ok(RgbaImage { width, height, rgba })
}

/// The power of two nearest `side` (ties round up), within `MIN_SIDE..=max_side`.
fn fit_side(side: u32, max_side: u16) -> u16 {
    let lower = if side == 0 { 1 } else { 1u32 << (31 - side.leading_zeros()) };
    let nearest = if side - lower >= lower * 2 - side { lower * 2 } else { lower };
    nearest.clamp(u32::from(MIN_SIDE), u32::from(max_side)) as u16
}

/// Whether both sides are powers of two in `MIN_SIDE..=max_side`.
pub fn is_fitted(image: &RgbaImage, max_side: u16) -> bool {
    [image.width, image.height].iter().all(|&s| s.is_power_of_two() && s >= u32::from(MIN_SIDE) && s <= u32::from(max_side))
}

/// Resize `image` so each side is a power of two in `MIN_SIDE..=max_side`
/// (the nearest one), by area averaging. An image that already fits is
/// returned unchanged. `max_side` must be a power of two of at most 1024.
pub fn fit_power_of_two(image: &RgbaImage, max_side: u16) -> Result<RgbaImage> {
    if !max_side.is_power_of_two() || !(MIN_SIDE..=1024).contains(&max_side) {
        return Err(asset(format!("maximum texture side {max_side} must be a power of two in 8..=1024")));
    }
    let expected = (image.width as usize).checked_mul(image.height as usize).and_then(|n| n.checked_mul(4));
    if image.width == 0 || image.height == 0 || expected != Some(image.rgba.len()) {
        return Err(asset("image dimensions do not match its pixels"));
    }
    if is_fitted(image, max_side) {
        return Ok(image.clone());
    }
    let (nw, nh) = (usize::from(fit_side(image.width, max_side)), usize::from(fit_side(image.height, max_side)));
    let mut rgba = reserve(nw * nh * 4, "resized texture")?;
    let (sw, sh) = (image.width as usize, image.height as usize);
    for y in 0..nh {
        let (y0, y1) = (y as f64 * sh as f64 / nh as f64, (y + 1) as f64 * sh as f64 / nh as f64);
        for x in 0..nw {
            let (x0, x1) = (x as f64 * sw as f64 / nw as f64, (x + 1) as f64 * sw as f64 / nw as f64);
            // Colour is averaged weighted by alpha so transparent pixels do
            // not bleed their (arbitrary) colour into opaque neighbours.
            let (mut colour, mut alpha, mut weight_sum) = ([0.0f64; 3], 0.0f64, 0.0f64);
            for sy in (y0.floor() as usize)..(y1.ceil() as usize).min(sh) {
                let wy = (y1.min(sy as f64 + 1.0) - y0.max(sy as f64)).max(0.0);
                for sx in (x0.floor() as usize)..(x1.ceil() as usize).min(sw) {
                    let w = wy * (x1.min(sx as f64 + 1.0) - x0.max(sx as f64)).max(0.0);
                    let p = &image.rgba[(sy * sw + sx) * 4..][..4];
                    let a = f64::from(p[3]);
                    for k in 0..3 {
                        colour[k] += w * a * f64::from(p[k]);
                    }
                    alpha += w * a;
                    weight_sum += w;
                }
            }
            let out = &mut rgba[(y * nw + x) * 4..][..4];
            if alpha > 0.0 && weight_sum > 0.0 {
                for k in 0..3 {
                    out[k] = (colour[k] / alpha).round().clamp(0.0, 255.0) as u8;
                }
                out[3] = (alpha / weight_sum).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Ok(RgbaImage { width: nw as u32, height: nh as u32, rgba })
}

/// A CMPR texture with its full mip chain, as stored in a stage TPL
/// (`stage_tpl::cmpr_chain_len` bytes: each level padded to 8x8 blocks).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CmprTexture {
    pub width: u16,
    pub height: u16,
    pub levels: u16,
    pub data: Vec<u8>,
}

/// Mip levels down to 1x1 for a `width` x `height` texture.
pub fn full_levels(width: u16, height: u16) -> u16 {
    (u16::BITS - width.max(height).max(1).leading_zeros()) as u16
}

/// CMPR-encode a fitted image ([`is_fitted`] with `max_side` up to 1024)
/// with a full mip chain.
pub fn encode_chain(image: &RgbaImage) -> Result<CmprTexture> {
    if !is_fitted(image, 1024) {
        return Err(asset(format!(
            "{}x{} is not a power-of-two size within 8..=1024; fit it first",
            image.width, image.height
        )));
    }
    let (width, height) = (image.width as u16, image.height as u16);
    let levels = full_levels(width, height);
    let data = crate::minimap::cmpr_chain(usize::from(width), usize::from(height), &image.rgba, usize::from(levels))?;
    debug_assert_eq!(Some(data.len()), crate::stage_tpl::cmpr_chain_len(width, height, levels));
    Ok(CmprTexture { width, height, levels, data })
}

/// PNG bytes to a stage-ready CMPR texture: decode, fit to a power of two
/// (at most `max_side`) and encode with mips.
pub fn png_to_cmpr(png: &[u8], max_side: u16) -> Result<CmprTexture> {
    encode_chain(&fit_power_of_two(&decode_png(png)?, max_side)?)
}

/// Decode the first (full-size) level of `texture` back to RGBA.
pub fn decode_base_level(texture: &CmprTexture) -> Result<RgbaImage> {
    let rgba = crate::tpl::decode_cmpr(texture.width, texture.height, &texture.data)?;
    Ok(RgbaImage { width: u32::from(texture.width), height: u32::from(texture.height), rgba })
}

/// Peak signal-to-noise ratio over the RGB channels of two equally sized
/// images, in dB; infinite for identical pixels.
pub fn psnr(a: &RgbaImage, b: &RgbaImage) -> Result<f64> {
    if (a.width, a.height) != (b.width, b.height) || a.rgba.len() != b.rgba.len() {
        return Err(asset("images differ in size"));
    }
    let (mut sum, mut n) = (0.0f64, 0usize);
    for (p, q) in a.rgba.chunks_exact(4).zip(b.rgba.chunks_exact(4)) {
        for k in 0..3 {
            let d = f64::from(p[k]) - f64::from(q[k]);
            sum += d * d;
            n += 1;
        }
    }
    if sum == 0.0 || n == 0 {
        return Ok(f64::INFINITY);
    }
    Ok(10.0 * (255.0f64 * 255.0 / (sum / n as f64)).log10())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn encode_png(width: u32, height: u32, color: png::ColorType, depth: png::BitDepth, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(color);
        encoder.set_depth(depth);
        encoder.write_header().unwrap().write_image_data(data).unwrap();
        out
    }

    /// Smooth colour field with a soft-edged disc: what a road or sign
    /// texture looks like to a 4x4-block, two-endpoint colour codec.
    pub(crate) fn sample_image(side: u32) -> RgbaImage {
        let mut rgba = Vec::new();
        for y in 0..side {
            for x in 0..side {
                let (fx, fy) = (x as f32 / side as f32, y as f32 / side as f32);
                let d = ((fx - 0.5).powi(2) + (fy - 0.5).powi(2)).sqrt();
                let disc = (1.0 - ((d - 0.25) * 24.0).clamp(0.0, 1.0)) * 90.0;
                rgba.extend_from_slice(&[
                    (60.0 + 140.0 * fx + disc).min(255.0) as u8,
                    (40.0 + 150.0 * fy) as u8,
                    (200.0 - 120.0 * fx * fy + disc * 0.3) as u8,
                    255,
                ]);
            }
        }
        RgbaImage { width: side, height: side, rgba }
    }

    #[test]
    fn cmpr_encode_decode_meets_the_psnr_threshold() {
        for side in [32u32, 64, 128] {
            let image = sample_image(side);
            let texture = encode_chain(&image).unwrap();
            assert_eq!(Some(texture.data.len()), crate::stage_tpl::cmpr_chain_len(side as u16, side as u16, texture.levels));
            let decoded = decode_base_level(&texture).unwrap();
            let db = psnr(&image, &decoded).unwrap();
            assert!(db >= 30.0, "{side}x{side}: PSNR {db:.2} dB is below the 30 dB threshold");
        }
        // Flat colours survive exactly up to RGB565 quantisation.
        let flat = RgbaImage { width: 16, height: 16, rgba: [200, 100, 50, 255].repeat(256) };
        let decoded = decode_base_level(&encode_chain(&flat).unwrap()).unwrap();
        assert!(psnr(&flat, &decoded).unwrap() >= 38.0);
        assert!(psnr(&flat, &flat).unwrap().is_infinite());
    }

    #[test]
    fn transparent_pixels_keep_their_alpha_bit() {
        let mut image = sample_image(16);
        for pixel in image.rgba.chunks_exact_mut(4).take(16 * 8) {
            pixel[3] = 0;
        }
        let decoded = decode_base_level(&encode_chain(&image).unwrap()).unwrap();
        assert!(decoded.rgba.chunks_exact(4).take(16 * 8).all(|p| p[3] == 0));
        assert!(decoded.rgba.chunks_exact(4).skip(16 * 8).all(|p| p[3] == 255));
    }

    #[test]
    fn mip_chains_have_every_level_down_to_one_pixel() {
        assert_eq!(full_levels(128, 128), 8);
        assert_eq!(full_levels(8, 8), 4);
        assert_eq!(full_levels(256, 32), 9);
        let texture = encode_chain(&sample_image(32)).unwrap();
        assert_eq!(texture.levels, 6);
    }

    #[test]
    fn png_color_types_decode_to_rgba() {
        let rgba = encode_png(2, 1, png::ColorType::Rgba, png::BitDepth::Eight, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(decode_png(&rgba).unwrap().rgba, [1, 2, 3, 4, 5, 6, 7, 8]);
        let rgb = encode_png(2, 1, png::ColorType::Rgb, png::BitDepth::Eight, &[1, 2, 3, 4, 5, 6]);
        assert_eq!(decode_png(&rgb).unwrap().rgba, [1, 2, 3, 255, 4, 5, 6, 255]);
        let grey = encode_png(2, 1, png::ColorType::Grayscale, png::BitDepth::Eight, &[9, 200]);
        assert_eq!(decode_png(&grey).unwrap().rgba, [9, 9, 9, 255, 200, 200, 200, 255]);
        let grey_alpha = encode_png(1, 1, png::ColorType::GrayscaleAlpha, png::BitDepth::Eight, &[7, 99]);
        assert_eq!(decode_png(&grey_alpha).unwrap().rgba, [7, 7, 7, 99]);
        let sixteen = encode_png(1, 1, png::ColorType::Rgb, png::BitDepth::Sixteen, &[0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc]);
        assert_eq!(decode_png(&sixteen).unwrap().rgba, [0x12, 0x56, 0x9a, 255]);
        let one_bit = encode_png(8, 1, png::ColorType::Grayscale, png::BitDepth::One, &[0b1010_0000]);
        assert_eq!(decode_png(&one_bit).unwrap().rgba[..8], [255, 255, 255, 255, 0, 0, 0, 255]);
    }

    #[test]
    fn palette_png_with_transparency_expands() {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, 2, 1);
            encoder.set_color(png::ColorType::Indexed);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_palette(vec![255, 0, 0, 0, 255, 0]);
            encoder.set_trns(vec![128u8, 255]);
            encoder.write_header().unwrap().write_image_data(&[0, 1]).unwrap();
        }
        assert_eq!(decode_png(&out).unwrap().rgba, [255, 0, 0, 128, 0, 255, 0, 255]);
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    fn chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = (body.len() as u32).to_be_bytes().to_vec();
        let mut payload = kind.to_vec();
        payload.extend_from_slice(body);
        out.extend_from_slice(&payload);
        out.extend_from_slice(&crc32(&payload).to_be_bytes());
        out
    }

    fn header_only(width: u32, height: u32) -> Vec<u8> {
        let mut ihdr = width.to_be_bytes().to_vec();
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        png.extend(chunk(b"IHDR", &ihdr));
        png
    }

    #[test]
    fn malformed_pngs_are_errors_not_panics() {
        let good = encode_png(8, 8, png::ColorType::Rgb, png::BitDepth::Eight, &[77; 8 * 8 * 3]);
        assert!(decode_png(&good).is_ok());
        assert!(decode_png(&[]).is_err());
        assert!(decode_png(b"not a png at all").is_err());
        assert!(decode_png(&good[..8]).is_err(), "signature only");
        for cut in [20, 33, good.len() / 2, good.len() - 30] {
            assert!(decode_png(&good[..cut]).is_err(), "truncated at {cut}");
        }
        let mut bad_crc = good.clone();
        bad_crc[29] ^= 0xff;
        assert!(decode_png(&bad_crc).is_err(), "corrupt IHDR checksum");
        let mut bad_data = good.clone();
        let mid = good.len() - 20;
        bad_data[mid] ^= 0xff;
        assert!(decode_png(&bad_data).is_err(), "corrupt IDAT");
        // Headers that promise gigabytes of pixels with no data behind them.
        for (w, h) in [(65_535, 65_535), (4097, 1), (1, 4097), (0x7fff_ffff, 0x7fff_ffff), (0, 8), (8, 0)] {
            let error = decode_png(&header_only(w, h)).unwrap_err().to_string();
            assert!(error.contains("PNG"), "{w}x{h}: {error}");
        }
    }

    #[test]
    fn every_mutation_of_a_png_is_handled() {
        let good = encode_png(16, 16, png::ColorType::Rgba, png::BitDepth::Eight, &sample_image(16).rgba);
        let mut state = 0x9e37_79b9u32;
        for _ in 0..600 {
            let mut mutated = good.clone();
            for _ in 0..3 {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = (state >> 8) as usize % mutated.len();
                mutated[at] ^= (state >> 3) as u8 | 1;
            }
            let _ = decode_png(&mutated);
        }
    }

    #[test]
    fn fitting_picks_the_nearest_power_of_two_within_limits() {
        let flat = |w: u32, h: u32| RgbaImage { width: w, height: h, rgba: [10, 20, 30, 255].repeat((w * h) as usize) };
        let fitted = fit_power_of_two(&flat(100, 60), 256).unwrap();
        assert_eq!((fitted.width, fitted.height), (128, 64));
        let fitted = fit_power_of_two(&flat(300, 5), 256).unwrap();
        assert_eq!((fitted.width, fitted.height), (256, 8), "clamped to the limits");
        let fitted = fit_power_of_two(&flat(1000, 1000), 128).unwrap();
        assert_eq!((fitted.width, fitted.height), (128, 128));
        assert!(fitted.rgba.chunks_exact(4).all(|p| p == [10, 20, 30, 255]), "area averaging keeps flat colour");
        let already = flat(64, 32);
        assert_eq!(fit_power_of_two(&already, 256).unwrap(), already);
        assert!(fit_power_of_two(&already, 100).is_err(), "limit must be a power of two");
        assert!(fit_power_of_two(&already, 2048).is_err());
        let broken = RgbaImage { width: 4, height: 4, rgba: vec![0; 3] };
        assert!(fit_power_of_two(&broken, 256).is_err());
        assert!(encode_chain(&flat(100, 60)).is_err(), "encoding needs a fitted image");
    }

    #[test]
    fn resizing_keeps_the_picture() {
        let image = sample_image(100);
        let fitted = fit_power_of_two(&image, 256).unwrap();
        assert_eq!((fitted.width, fitted.height), (128, 128));
        let back = fit_power_of_two(&RgbaImage { width: 128, height: 128, rgba: fitted.rgba.clone() }, 64).unwrap();
        assert_eq!(back.width, 64);
        // Corner colours stay put through a resize.
        let corner = |i: &RgbaImage, x: u32, y: u32| i.rgba[((y * i.width + x) * 4) as usize..][..3].to_vec();
        for (a, b) in corner(&image, 0, 0).into_iter().zip(corner(&fitted, 0, 0)) {
            assert!(a.abs_diff(b) <= 8);
        }
    }

    #[test]
    fn png_to_cmpr_end_to_end() {
        let source = sample_image(96);
        let png = encode_png(96, 96, png::ColorType::Rgba, png::BitDepth::Eight, &source.rgba);
        let texture = png_to_cmpr(&png, 256).unwrap();
        assert_eq!((texture.width, texture.height), (128, 128), "96 rounds up to 128");
        let reference = fit_power_of_two(&source, 256).unwrap();
        let db = psnr(&reference, &decode_base_level(&texture).unwrap()).unwrap();
        assert!(db >= 30.0, "{db}");
        assert!(png_to_cmpr(&png, 64).unwrap().width == 64);
    }
}
