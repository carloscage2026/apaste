//! Pure-Rust clipboard format codecs (`CF_HTML`, `CF_DIB` <-> PNG) shared across platforms and tests.

use image::ImageFormat;
use std::io::Cursor;

const BITMAPINFOHEADER_SIZE: usize = 40;
const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;
const MAX_DIB_DIMENSION: u32 = 16_384;

/// Encodes raw RGBA8 pixel data into PNG bytes.
pub(crate) fn encode_rgba_png(width: u32, height: u32, rgba: Vec<u8>) -> Option<Vec<u8>> {
    let img = image::RgbaImage::from_raw(width, height, rgba)?;
    let mut cursor = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut cursor, ImageFormat::Png)
        .ok()?;
    Some(cursor.into_inner())
}

/// Extracts the HTML fragment from Windows `CF_HTML` (`HTML Format`) clipboard bytes.
#[must_use]
pub fn extract_cf_html(raw: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(raw).ok()?;
    let trimmed = text.trim_end_matches('\0');

    if let Some(frag) = slice_cf_html_range(trimmed, "StartFragment:", "EndFragment:") {
        return Some(frag);
    }
    if let Some(html) = slice_cf_html_range(trimmed, "StartHTML:", "EndHTML:") {
        return Some(html);
    }

    if let (Some(s), Some(e)) = (
        trimmed.find("<!--StartFragment-->"),
        trimmed.find("<!--EndFragment-->"),
    ) {
        let frag_start = s + "<!--StartFragment-->".len();
        if frag_start <= e {
            return Some(trimmed[frag_start..e].trim().to_owned());
        }
    }

    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn slice_cf_html_range(text: &str, start_key: &str, end_key: &str) -> Option<String> {
    let start = parse_cf_html_offset(text, start_key)?;
    let end = parse_cf_html_offset(text, end_key)?;
    if start < end
        && end <= text.len()
        && text.is_char_boundary(start)
        && text.is_char_boundary(end)
    {
        Some(text[start..end].trim().to_owned())
    } else {
        None
    }
}

fn parse_cf_html_offset(header: &str, key: &str) -> Option<usize> {
    let line = header.lines().find(|l| l.starts_with(key))?;
    line.strip_prefix(key)?.trim().parse::<usize>().ok()
}

/// Wraps an HTML fragment in Windows `CF_HTML` (`HTML Format`) header framing.
#[must_use]
pub fn wrap_cf_html(fragment: &str) -> String {
    let prefix = "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n";
    let html_open = "<html><body>\r\n<!--StartFragment-->";
    let html_close = "<!--EndFragment-->\r\n</body></html>";

    let start_html = prefix.len();
    let start_fragment = start_html + html_open.len();
    let end_fragment = start_fragment + fragment.len();
    let end_html = end_fragment + html_close.len();

    format!(
        "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n{html_open}{fragment}{html_close}"
    )
}

struct DibHeader {
    header_size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    colors_used: u32,
}

impl DibHeader {
    fn parse(dib: &[u8]) -> Option<Self> {
        if dib.len() < BITMAPINFOHEADER_SIZE {
            return None;
        }
        let header_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]);
        if (header_size as usize) < BITMAPINFOHEADER_SIZE || dib.len() < header_size as usize {
            return None;
        }
        Some(Self {
            header_size,
            width: i32::from_le_bytes([dib[4], dib[5], dib[6], dib[7]]),
            height: i32::from_le_bytes([dib[8], dib[9], dib[10], dib[11]]),
            planes: u16::from_le_bytes([dib[12], dib[13]]),
            bit_count: u16::from_le_bytes([dib[14], dib[15]]),
            compression: u32::from_le_bytes([dib[16], dib[17], dib[18], dib[19]]),
            colors_used: u32::from_le_bytes([dib[32], dib[33], dib[34], dib[35]]),
        })
    }

    fn bitfields_mask_bytes(&self) -> u32 {
        if self.compression == BI_BITFIELDS && self.header_size as usize == BITMAPINFOHEADER_SIZE {
            12
        } else {
            0
        }
    }
}

/// Converts Windows `CF_DIB` / `CF_DIBV5` bytes into PNG bytes.
///
/// Handles standard 24-bit and 32-bit `BI_RGB`/`BI_BITFIELDS` DIBs directly (fixing the
/// common Windows all-zero alpha channel quirk), and falls back to `image`'s BMP decoder
/// with a synthesized `BITMAPFILEHEADER` for indexed/16-bit/RLE DIBs.
#[must_use]
pub fn dib_to_png(dib: &[u8]) -> Option<Vec<u8>> {
    let header = DibHeader::parse(dib)?;
    decode_standard_dib_to_png(dib, &header).or_else(|| decode_dib_via_bmp_header(dib, &header))
}

fn decode_standard_dib_to_png(dib: &[u8], header: &DibHeader) -> Option<Vec<u8>> {
    if header.planes != 1 || header.width <= 0 || header.height == 0 {
        return None;
    }
    if header.compression != BI_RGB
        && !(header.compression == BI_BITFIELDS && header.bit_count == 32)
    {
        return None;
    }

    let width = header.width as u32;
    let top_down = header.height < 0;
    let height = header.height.unsigned_abs();
    if width > MAX_DIB_DIMENSION || height > MAX_DIB_DIMENSION {
        return None;
    }

    let pixel_offset = (header.header_size + header.bitfields_mask_bytes()) as usize;
    let pixels = dib.get(pixel_offset..)?;

    let bytes_per_pixel = match header.bit_count {
        24 => 3usize,
        32 => 4usize,
        _ => return None,
    };
    let row_stride = (width as usize * bytes_per_pixel).div_ceil(4) * 4;
    let needed = row_stride.checked_mul(height as usize)?;
    if pixels.len() < needed {
        return None;
    }

    let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
    let has_nonzero_alpha = header.bit_count == 32
        && (0..height as usize).any(|y| {
            let src_y = if top_down { y } else { height as usize - 1 - y };
            let row = &pixels[src_y * row_stride..src_y * row_stride + (width as usize) * 4];
            row.as_chunks::<4>().0.iter().any(|px| px[3] != 0)
        });

    for y in 0..height as usize {
        let src_y = if top_down { y } else { height as usize - 1 - y };
        let src_row = &pixels[src_y * row_stride..];
        let dst_row = &mut rgba[y * (width as usize) * 4..(y + 1) * (width as usize) * 4];
        for x in 0..width as usize {
            let s = x * bytes_per_pixel;
            let d = x * 4;
            dst_row[d] = src_row[s + 2];
            dst_row[d + 1] = src_row[s + 1];
            dst_row[d + 2] = src_row[s];
            dst_row[d + 3] = if header.bit_count == 32 && has_nonzero_alpha {
                src_row[s + 3]
            } else {
                255
            };
        }
    }

    encode_rgba_png(width, height, rgba)
}

fn decode_dib_via_bmp_header(dib: &[u8], header: &DibHeader) -> Option<Vec<u8>> {
    let palette_entries = if header.colors_used > 0 {
        header.colors_used
    } else if header.bit_count <= 8 {
        1u32 << header.bit_count
    } else {
        0
    };
    let bf_off_bits = 14u32
        .checked_add(header.header_size)?
        .checked_add(header.bitfields_mask_bytes())?
        .checked_add(palette_entries.checked_mul(4)?)?;
    let bf_size = 14u32.checked_add(u32::try_from(dib.len()).ok()?)?;

    let mut bmp = Vec::with_capacity(14 + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&bf_size.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&bf_off_bits.to_le_bytes());
    bmp.extend_from_slice(dib);

    let img = image::load_from_memory_with_format(&bmp, ImageFormat::Bmp).ok()?;
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, ImageFormat::Png).ok()?;
    Some(cursor.into_inner())
}

/// Converts PNG bytes into a 32-bit bottom-up Windows `CF_DIB` buffer.
#[must_use]
pub fn png_to_dib(png: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(png).ok()?.to_rgba8();
    let width = img.width();
    let height = img.height();
    let raw = img.into_raw();

    let image_size = width.checked_mul(height)?.checked_mul(4)?;
    let mut out = Vec::with_capacity(BITMAPINFOHEADER_SIZE + image_size as usize);

    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&(BITMAPINFOHEADER_SIZE as u32).to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&BI_RGB.to_le_bytes());
    out.extend_from_slice(&image_size.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let stride = (width as usize) * 4;
    for y in (0..height as usize).rev() {
        let row = &raw[y * stride..(y + 1) * stride];
        for px in row.as_chunks::<4>().0 {
            out.push(px[2]);
            out.push(px[1]);
            out.push(px[0]);
            out.push(px[3]);
        }
    }
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn cf_html_and_dib_codecs_roundtrip() {
        let framed = wrap_cf_html("<b>Hello 世界</b>");
        let extracted = extract_cf_html(framed.as_bytes()).unwrap();
        assert_eq!(extracted, "<b>Hello 世界</b>");

        let fallback = b"<html><!--StartFragment--><i>Hi</i><!--EndFragment--></html>";
        assert_eq!(extract_cf_html(fallback).as_deref(), Some("<i>Hi</i>"));

        let png = encode_rgba_png(3, 2, [10, 20, 30, 255].repeat(6)).unwrap();
        let dib = png_to_dib(&png).unwrap();
        let back_png = dib_to_png(&dib).unwrap();
        let decoded = image::load_from_memory(&back_png).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (3, 2));
        assert_eq!(decoded.get_pixel(0, 0).0, [10, 20, 30, 255]);
    }

    #[test]
    fn dib_all_zero_alpha_defaults_to_opaque() {
        let png = encode_rgba_png(2, 2, [12, 34, 56, 0].repeat(4)).unwrap();
        let dib = png_to_dib(&png).unwrap();
        let back_png = dib_to_png(&dib).unwrap();
        let decoded = image::load_from_memory(&back_png).unwrap().to_rgba8();
        assert_eq!(decoded.get_pixel(0, 0).0, [12, 34, 56, 255]);
    }
}
