use std::io::Cursor;
use std::path::Path;

use image::{DynamicImage, ImageBuffer, ImageEncoder};
use serde::{Deserialize, Serialize};
use sigmaray_core::{BitDepth, ColorSpace, Error, Image, MapKind, Result};

/// File formats Sigmaray can write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    Png,
    Jpg,
    Tiff,
    Exr,
    /// Radiance RGBE, the usual exchange format for HDR sky and environment maps.
    Hdr,
    Tga,
    Bmp,
    Webp,
    Dds,
}

impl ImageFormat {
    pub fn from_path(path: &Path) -> Result<Self> {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        Self::from_extension(&ext).ok_or_else(|| Error::input(format!("unsupported output extension '.{ext}'")))
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        Some(match ext {
            "png" => Self::Png,
            "jpg" | "jpeg" => Self::Jpg,
            "tif" | "tiff" => Self::Tiff,
            "exr" => Self::Exr,
            "hdr" => Self::Hdr,
            "tga" => Self::Tga,
            "bmp" => Self::Bmp,
            "webp" => Self::Webp,
            "dds" => Self::Dds,
            _ => return None,
        })
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpg => "jpg",
            Self::Tiff => "tif",
            Self::Exr => "exr",
            Self::Hdr => "hdr",
            Self::Tga => "tga",
            Self::Bmp => "bmp",
            Self::Webp => "webp",
            Self::Dds => "dds",
        }
    }

    /// Clamp a requested bit depth to what the format supports.
    pub fn supported_depth(self, wanted: BitDepth) -> BitDepth {
        match self {
            Self::Exr | Self::Hdr => BitDepth::F32,
            Self::Png | Self::Tiff => match wanted {
                BitDepth::F32 => BitDepth::U16,
                d => d,
            },
            _ => BitDepth::U8,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SaveOptions {
    pub bit_depth: Option<BitDepth>,
    /// JPEG/WebP quality 1..=100.
    pub quality: u8,
}

impl Default for SaveOptions {
    fn default() -> Self {
        Self { bit_depth: None, quality: 95 }
    }
}

/// Load an image from disk. Integer formats are tagged sRGB unless `kind` says the data is non-color;
/// float formats (EXR, HDR) are tagged linear.
pub fn load_image(path: impl AsRef<Path>, kind: Option<MapKind>) -> Result<Image> {
    let path = path.as_ref();
    if !path.exists() {
        return Err(Error::NotFound(path.display().to_string()));
    }
    let bytes = std::fs::read(path)?;
    load_image_bytes(&bytes, kind).map_err(|e| Error::input(format!("{}: {e}", path.display())))
}

pub fn load_image_bytes(bytes: &[u8], kind: Option<MapKind>) -> Result<Image> {
    let dynimg = image::load_from_memory(bytes).map_err(|e| Error::input(e.to_string()))?;
    Ok(from_dynamic(dynimg, kind))
}

fn from_dynamic(dynimg: DynamicImage, kind: Option<MapKind>) -> Image {
    use image::ColorType as C;
    let color = dynimg.color();
    let is_float = matches!(color, C::Rgb32F | C::Rgba32F);
    let channels = color.channel_count();
    let (w, h) = (dynimg.width(), dynimg.height());
    let data: Vec<f32> = match channels {
        1 => dynimg.to_luma32f().into_raw(),
        2 => dynimg.to_luma_alpha32f().into_raw(),
        3 => dynimg.to_rgb32f().into_raw(),
        _ => dynimg.to_rgba32f().into_raw(),
    };
    let mut img = Image::from_vec(w, h, channels.clamp(1, 4), data).expect("decoder returned consistent buffer");
    let kind = kind.unwrap_or(MapKind::BaseColor);
    img.kind = kind;
    img.color_space = if !kind.is_color() {
        ColorSpace::NonColor
    } else if is_float {
        ColorSpace::Linear
    } else {
        ColorSpace::Srgb
    };
    img
}

/// Prepare values for integer encoding: sRGB-encode color data and clamp to 0..1.
fn encode_values(img: &Image) -> Image {
    let mut out = if img.color_space == ColorSpace::Linear { img.to_srgb() } else { img.clone() };
    out.clamp01();
    out
}

fn to_dynamic(img: &Image, depth: BitDepth) -> DynamicImage {
    let (w, h) = img.dims();
    match depth {
        BitDepth::F32 => {
            // EXR stores linear floats; encode sRGB-tagged data back to linear.
            let lin = img.to_linear().to_channels(if img.channels() == 4 || img.channels() == 2 { 4 } else { 3 });
            if lin.channels() == 4 {
                DynamicImage::ImageRgba32F(ImageBuffer::from_raw(w, h, lin.into_vec()).unwrap())
            } else {
                DynamicImage::ImageRgb32F(ImageBuffer::from_raw(w, h, lin.into_vec()).unwrap())
            }
        }
        BitDepth::U16 => {
            let enc = encode_values(img);
            let raw: Vec<u16> = enc.data().iter().map(|v| (v * 65535.0).round() as u16).collect();
            match enc.channels() {
                1 => DynamicImage::ImageLuma16(ImageBuffer::from_raw(w, h, raw).unwrap()),
                2 => DynamicImage::ImageLumaA16(ImageBuffer::from_raw(w, h, raw).unwrap()),
                3 => DynamicImage::ImageRgb16(ImageBuffer::from_raw(w, h, raw).unwrap()),
                _ => DynamicImage::ImageRgba16(ImageBuffer::from_raw(w, h, raw).unwrap()),
            }
        }
        BitDepth::U8 => {
            let enc = encode_values(img);
            let raw: Vec<u8> = enc.data().iter().map(|v| (v * 255.0).round() as u8).collect();
            match enc.channels() {
                1 => DynamicImage::ImageLuma8(ImageBuffer::from_raw(w, h, raw).unwrap()),
                2 => DynamicImage::ImageLumaA8(ImageBuffer::from_raw(w, h, raw).unwrap()),
                3 => DynamicImage::ImageRgb8(ImageBuffer::from_raw(w, h, raw).unwrap()),
                _ => DynamicImage::ImageRgba8(ImageBuffer::from_raw(w, h, raw).unwrap()),
            }
        }
    }
}

/// Save an image; format is chosen from the extension. Returns the bit depth actually written.
pub fn save_image(img: &Image, path: impl AsRef<Path>, opts: SaveOptions) -> Result<BitDepth> {
    let path = path.as_ref();
    let format = ImageFormat::from_path(path)?;
    let depth = format.supported_depth(opts.bit_depth.unwrap_or_else(|| img.kind.default_bit_depth()));
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = encode(img, format, depth, opts.quality)?;
    std::fs::write(path, bytes)?;
    Ok(depth)
}

/// Encode an image to bytes in the given format.
pub fn encode(img: &Image, format: ImageFormat, depth: BitDepth, quality: u8) -> Result<Vec<u8>> {
    let depth = format.supported_depth(depth);
    let err = |e: image::ImageError| Error::other(format!("encode failed: {e}"));
    let mut buf = Cursor::new(Vec::new());
    match format {
        ImageFormat::Jpg => {
            let d = to_dynamic(&img.to_channels(if img.channels() <= 2 { 1 } else { 3 }), BitDepth::U8);
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality.clamp(1, 100)).write_image(d.as_bytes(), d.width(), d.height(), d.color().into()).map_err(err)?;
        }
        ImageFormat::Exr => to_dynamic(img, BitDepth::F32).write_to(&mut buf, image::ImageFormat::OpenExr).map_err(err)?,
        ImageFormat::Hdr => {
            let mut lin = img.to_linear().to_channels(3);
            lin.map_inplace(|v| v.max(0.0));
            let (w, h) = lin.dims();
            DynamicImage::ImageRgb32F(ImageBuffer::from_raw(w, h, lin.into_vec()).unwrap()).write_to(&mut buf, image::ImageFormat::Hdr).map_err(err)?
        }
        ImageFormat::Png => to_dynamic(img, depth).write_to(&mut buf, image::ImageFormat::Png).map_err(err)?,
        ImageFormat::Tiff => to_dynamic(img, depth).write_to(&mut buf, image::ImageFormat::Tiff).map_err(err)?,
        ImageFormat::Tga => to_dynamic(img, BitDepth::U8).write_to(&mut buf, image::ImageFormat::Tga).map_err(err)?,
        ImageFormat::Bmp => to_dynamic(&img.to_channels(3), BitDepth::U8).write_to(&mut buf, image::ImageFormat::Bmp).map_err(err)?,
        ImageFormat::Webp => {
            let c = if img.channels() == 4 || img.channels() == 2 { 4 } else { 3 };
            to_dynamic(&img.to_channels(c), BitDepth::U8).write_to(&mut buf, image::ImageFormat::WebP).map_err(err)?
        }
        ImageFormat::Dds => return encode_dds(img),
    }
    Ok(buf.into_inner())
}

#[cfg(feature = "dds")]
fn encode_dds(img: &Image) -> Result<Vec<u8>> {
    use image_dds::{ImageFormat as F, Mipmaps, Quality};
    let format = match img.kind {
        MapKind::Normal | MapKind::BentNormal => F::BC5RgUnorm,
        k if img.channels() == 1 && !k.is_color() => F::BC4RUnorm,
        k if k.is_color() => F::BC7RgbaUnormSrgb,
        _ => F::BC7RgbaUnorm,
    };
    let rgba = to_dynamic(&img.to_channels(4), BitDepth::U8).to_rgba8();
    let dds = image_dds::dds_from_image(&rgba, format, Quality::Normal, Mipmaps::GeneratedAutomatic).map_err(|e| Error::other(format!("dds encode failed: {e}")))?;
    let mut out = Vec::new();
    dds.write(&mut out).map_err(|e| Error::other(format!("dds write failed: {e}")))?;
    Ok(out)
}

#[cfg(not(feature = "dds"))]
fn encode_dds(_img: &Image) -> Result<Vec<u8>> {
    Err(Error::Unavailable("DDS export requires the 'dds' feature".into()))
}

/// Small 8-bit PNG used for GUI previews and MCP thumbnails.
pub fn encode_png_preview(img: &Image, max_side: u32) -> Result<Vec<u8>> {
    let small = sigmaray_core::imgproc::fit_within(img, max_side, sigmaray_core::Wrap::Clamp);
    let display = display_image(&small);
    encode(&display, ImageFormat::Png, BitDepth::U8, 90)
}

/// Remap an image into a displayable 0..1 range (normalizes unbounded data such as heights or positions).
pub fn display_image(img: &Image) -> Image {
    match img.kind {
        MapKind::Height | MapKind::Displacement | MapKind::Depth | MapKind::Position | MapKind::Curvature | MapKind::Thickness | MapKind::SeamError => {
            let (lo, hi) = img.min_max();
            if lo < 0.0 || hi > 1.0 {
                let mut n = img.normalized();
                n.kind = img.kind;
                n.color_space = img.color_space;
                return n;
            }
            img.clone()
        }
        _ => img.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png16_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("h.png");
        let img = Image::from_fn_gray(8, 8, |x, y| (x + y) as f32 / 14.0).with_kind(MapKind::Height);
        let d = save_image(&img, &p, SaveOptions::default()).unwrap();
        assert_eq!(d, BitDepth::U16);
        let back = load_image(&p, Some(MapKind::Height)).unwrap();
        assert_eq!(back.channels(), 1);
        for (a, b) in img.data().iter().zip(back.data()) {
            assert!((a - b).abs() < 1e-4);
        }
    }

    #[test]
    fn color_png8_roundtrip_is_srgb() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.png");
        let img = Image::filled(4, 4, 3, &[0.5, 0.25, 0.1]).with_kind(MapKind::Albedo);
        save_image(&img, &p, SaveOptions::default()).unwrap();
        let back = load_image(&p, None).unwrap().to_linear();
        assert!((back.get(0, 0, 0) - 0.5).abs() < 0.01);
    }

    #[test]
    fn exr_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("d.exr");
        let img = Image::from_fn_gray(4, 4, |x, _| x as f32 * 3.5).with_kind(MapKind::Displacement);
        save_image(&img, &p, SaveOptions::default()).unwrap();
        let back = load_image(&p, Some(MapKind::Displacement)).unwrap();
        assert!((back.get(3, 0, 0) - 10.5).abs() < 1e-4);
    }

    #[test]
    fn hdr_roundtrip_keeps_values_above_one() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sky.hdr");
        let mut img = Image::from_fn(8, 4, 3, |x, _, px| px.copy_from_slice(&[x as f32 * 2.0, 0.5, 0.25])).with_kind(MapKind::Environment);
        img.color_space = ColorSpace::Linear;
        assert_eq!(save_image(&img, &p, SaveOptions::default()).unwrap(), BitDepth::F32);
        let back = load_image(&p, Some(MapKind::Environment)).unwrap();
        assert_eq!(back.color_space, ColorSpace::Linear);
        assert!((back.get(7, 0, 0) - 14.0).abs() < 0.15, "{}", back.get(7, 0, 0));
        assert!((back.get(3, 2, 2) - 0.25).abs() < 0.01);
    }
}
