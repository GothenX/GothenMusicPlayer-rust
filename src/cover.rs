//! 封面：从音频文件里取出内嵌图片（ID3v2 APIC / FLAC PICTURE），
//! 缩到 64×64 的 RGBA，交给宿主做动态纹理。
//!
//! 拿不到封面不算错误：调用方画一个字母占位块就行。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use image::imageops::FilterType;

/// 封面缩放到的边长（像素）。64 够用，纹理小、上传快。
pub const COVER_SIDE: u32 = 64;

/// 封面墙用的边长：格子比播放器封面大，96 够清楚又不占显存。
pub const WALL_SIDE: u32 = 96;

/// 读取 `path` 的内嵌封面，返回 `(边长, 边长, RGBA 像素)`。
pub fn load(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    load_sized(path, COVER_SIDE)
}

/// 按指定边长解封面（封面墙要更大的图）。
pub fn load_sized(path: &Path, side: u32) -> Option<(u32, u32, Vec<u8>)> {
    let side = side.clamp(16, 512);
    let bytes = embedded_picture(path)?;
    let image = image::load_from_memory(&bytes).ok()?;
    let resized = image.resize_exact(side, side, FilterType::Triangle);
    let rgba = resized.to_rgba8();
    Some((side, side, rgba.into_raw()))
}

/// 只取内嵌图片的原始字节。
pub fn embedded_picture(path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let mut header = [0u8; 10];
    if file.read_exact(&mut header).is_err() {
        return None;
    }
    if &header[0..3] == b"ID3" {
        return id3_picture(&mut file, &header);
    }
    if &header[0..4] == b"fLaC" {
        file.seek(SeekFrom::Start(4)).ok()?;
        return flac_picture(&mut file);
    }
    if &header[0..4] == b"OggS" {
        // OGG 的封面藏在 Vorbis 注释里（base64 的 METADATA_BLOCK_PICTURE）。
        return ogg_picture(path);
    }
    None
}

/// 在 OGG 文件里找 `METADATA_BLOCK_PICTURE=<base64>`，解出图片字节。
fn ogg_picture(path: &Path) -> Option<Vec<u8>> {
    const NEEDLE: &[u8] = b"METADATA_BLOCK_PICTURE=";
    let mut bytes = Vec::new();
    File::open(path).ok()?.take(8 << 20).read_to_end(&mut bytes).ok()?;
    let start = bytes
        .windows(NEEDLE.len())
        .position(|window| window == NEEDLE)?
        + NEEDLE.len();
    let encoded: Vec<u8> = bytes[start..]
        .iter()
        .copied()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'+' || *byte == b'/' || *byte == b'=')
        .collect();
    let decoded = base64_decode(&encoded)?;
    // 解开的是 FLAC 的 PICTURE 块，复用同一套解析。
    flac_picture_block(&decoded).or(Some(decoded))
}

/// 极简 base64 解码（只处理标准字母表，忽略空白由调用方保证）。
fn base64_decode(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in input {
        let value = match byte {
            b'A'..=b'Z' => u32::from(byte - b'A'),
            b'a'..=b'z' => u32::from(byte - b'a') + 26,
            b'0'..=b'9' => u32::from(byte - b'0') + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

fn syncsafe(value: &[u8]) -> usize {
    ((usize::from(value[0] & 0x7f)) << 21)
        | ((usize::from(value[1] & 0x7f)) << 14)
        | ((usize::from(value[2] & 0x7f)) << 7)
        | usize::from(value[3] & 0x7f)
}

fn id3_picture(file: &mut File, header: &[u8; 10]) -> Option<Vec<u8>> {
    let major = header[3];
    if !(3..=4).contains(&major) {
        return None;
    }
    let flags = header[5];
    let size = syncsafe(&header[6..10]).min(8 << 20);
    let mut tag = vec![0u8; size];
    file.read_exact(&mut tag).ok()?;
    let mut offset = 0usize;
    // 扩展头（v2.3/v2.4 的 flags bit 6）。
    if flags & 0x40 != 0 && tag.len() >= 4 {
        let ext = if major == 4 {
            syncsafe(&tag[0..4])
        } else {
            u32::from_be_bytes([tag[0], tag[1], tag[2], tag[3]]) as usize
        };
        offset = ext.min(tag.len());
    }
    while offset + 10 <= tag.len() {
        let id = &tag[offset..offset + 4];
        if id[0] == 0 {
            break;
        }
        let frame_size = if major == 4 {
            syncsafe(&tag[offset + 4..offset + 8])
        } else {
            u32::from_be_bytes([
                tag[offset + 4],
                tag[offset + 5],
                tag[offset + 6],
                tag[offset + 7],
            ]) as usize
        };
        let start = offset + 10;
        let end = start.checked_add(frame_size)?.min(tag.len());
        if frame_size == 0 || start >= end {
            break;
        }
        if id == b"APIC" {
            let body = &tag[start..end];
            if let Some(picture) = apic_payload(body) {
                return Some(picture.to_vec());
            }
        }
        offset = end;
    }
    None
}

/// APIC：编码字节 + MIME(0 结尾) + 图片类型 + 描述(0 结尾) + 图片数据。
fn apic_payload(body: &[u8]) -> Option<&[u8]> {
    if body.is_empty() {
        return None;
    }
    let rest = &body[1..];
    let mime_end = rest.iter().position(|byte| *byte == 0)?;
    let rest = rest.get(mime_end + 1..)?;
    // 跳过图片类型字节。
    let rest = rest.get(1..)?;
    let description_end = rest.iter().position(|byte| *byte == 0)?;
    let picture = rest.get(description_end + 1..)?;
    if picture.is_empty() {
        None
    } else {
        Some(picture)
    }
}

fn flac_picture(file: &mut File) -> Option<Vec<u8>> {
    for _ in 0..64 {
        let mut head = [0u8; 4];
        file.read_exact(&mut head).ok()?;
        let last = head[0] & 0x80 != 0;
        let block_type = head[0] & 0x7f;
        let length =
            (usize::from(head[1]) << 16) | (usize::from(head[2]) << 8) | usize::from(head[3]);
        if block_type == 6 {
            let mut block = vec![0u8; length.min(8 << 20)];
            file.read_exact(&mut block).ok()?;
            return flac_picture_block(&block);
        }
        file.seek(SeekFrom::Current(length as i64)).ok()?;
        if last {
            return None;
        }
    }
    None
}

/// PICTURE 块：类型(4) + MIME 长度(4) + MIME + 描述长度(4) + 描述 + 宽高深色(16) + 数据长度(4) + 数据。
fn flac_picture_block(block: &[u8]) -> Option<Vec<u8>> {
    let mut cursor = 4usize;
    let mime_len = read_u32(block, cursor)?;
    cursor += 4 + mime_len;
    let description_len = read_u32(block, cursor)?;
    cursor += 4 + description_len;
    cursor += 16;
    let data_len = read_u32(block, cursor)?;
    cursor += 4;
    let data = block.get(cursor..cursor.checked_add(data_len)?)?;
    if data.is_empty() {
        None
    } else {
        Some(data.to_vec())
    }
}

fn read_u32(bytes: &[u8], at: usize) -> Option<usize> {
    let slice = bytes.get(at..at + 4)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn png_bytes() -> Vec<u8> {
        let image = image::RgbaImage::from_fn(8, 8, |x, y| {
            image::Rgba([(x * 30) as u8, (y * 30) as u8, 128, 255])
        });
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.subsec_nanos())
            .unwrap_or(0);
        dir.join(format!("gmp-cover-{name}-{nanos}.bin"))
    }

    fn base64_encode(input: &[u8]) -> String {
        const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in input.chunks(3) {
            let mut buffer = 0u32;
            for (index, byte) in chunk.iter().enumerate() {
                buffer |= u32::from(*byte) << (16 - index * 8);
            }
            let count = chunk.len();
            for index in 0..4 {
                if index <= count {
                    let value = (buffer >> (18 - index * 6)) & 0x3f;
                    out.push(TABLE[value as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    fn id3_tag(png: &[u8]) -> Vec<u8> {
        let mut frame = Vec::new();
        frame.push(0u8); // 编码：ISO-8859-1
        frame.extend_from_slice(b"image/png\0");
        frame.push(3); // 封面（正面）
        frame.push(0); // 空描述
        frame.extend_from_slice(png);

        let mut tag = Vec::new();
        tag.extend_from_slice(b"ID3");
        tag.extend_from_slice(&[3, 0]); // v2.3
        tag.push(0); // flags
        let size = frame.len() + 10;
        tag.extend_from_slice(&[
            ((size >> 21) & 0x7f) as u8,
            ((size >> 14) & 0x7f) as u8,
            ((size >> 7) & 0x7f) as u8,
            (size & 0x7f) as u8,
        ]);
        tag.extend_from_slice(b"APIC");
        tag.extend_from_slice(&(frame.len() as u32).to_be_bytes());
        tag.extend_from_slice(&[0, 0]); // frame flags
        tag.extend_from_slice(&frame);
        tag
    }

    #[test]
    fn reads_id3_apic() {
        let png = png_bytes();
        let path = temp("id3");
        File::create(&path)
            .unwrap()
            .write_all(&id3_tag(&png))
            .unwrap();
        let picture = embedded_picture(&path).expect("APIC");
        assert_eq!(picture, png);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn decodes_cover_into_rgba() {
        let png = png_bytes();
        let path = temp("decode");
        File::create(&path)
            .unwrap()
            .write_all(&id3_tag(&png))
            .unwrap();
        let (width, height, pixels) = load(&path).expect("cover");
        assert_eq!((width, height), (COVER_SIDE, COVER_SIDE));
        assert_eq!(pixels.len() as u32, COVER_SIDE * COVER_SIDE * 4);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn reads_flac_picture_block() {
        let png = png_bytes();
        let mut block = Vec::new();
        block.extend_from_slice(&3u32.to_be_bytes());
        block.extend_from_slice(&9u32.to_be_bytes());
        block.extend_from_slice(b"image/png");
        block.extend_from_slice(&0u32.to_be_bytes());
        block.extend_from_slice(&[0, 0, 0, 64]); // 宽
        block.extend_from_slice(&[0, 0, 0, 64]); // 高
        block.extend_from_slice(&[0, 0, 0, 32]); // 色深
        block.extend_from_slice(&[0, 0, 0, 0]); // 颜色数
        block.extend_from_slice(&(png.len() as u32).to_be_bytes());
        block.extend_from_slice(&png);

        let path = temp("flac");
        let mut file = File::create(&path).unwrap();
        file.write_all(b"fLaC").unwrap();
        file.write_all(&[
            0x80 | 6,
            ((block.len() >> 16) & 0xff) as u8,
            ((block.len() >> 8) & 0xff) as u8,
            (block.len() & 0xff) as u8,
        ])
        .unwrap();
        file.write_all(&block).unwrap();
        drop(file);

        let picture = embedded_picture(&path).expect("PICTURE");
        assert_eq!(picture, png);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn base64_round_trips_known_vector() {
        // "Man" 的 base64 是 "TWFu"。
        assert_eq!(base64_decode(b"TWFu").unwrap(), b"Man".to_vec());
        assert_eq!(base64_decode(b"TWE=").unwrap(), b"Ma".to_vec());
        assert!(base64_decode(b"TW*u").is_none());
    }

    #[test]
    fn reads_ogg_metadata_block_picture() {
        let png = png_bytes();
        let mut picture = Vec::new();
        picture.extend_from_slice(&3u32.to_be_bytes());
        picture.extend_from_slice(&9u32.to_be_bytes());
        picture.extend_from_slice(b"image/png");
        picture.extend_from_slice(&0u32.to_be_bytes());
        picture.extend_from_slice(&[0, 0, 0, 8]);
        picture.extend_from_slice(&[0, 0, 0, 8]);
        picture.extend_from_slice(&[0, 0, 0, 32]);
        picture.extend_from_slice(&[0, 0, 0, 0]);
        picture.extend_from_slice(&(png.len() as u32).to_be_bytes());
        picture.extend_from_slice(&png);

        let encoded = base64_encode(&picture);
        let path = temp("ogg");
        let mut file = File::create(&path).unwrap();
        file.write_all(b"OggS").unwrap();
        file.write_all(&[0u8; 20]).unwrap();
        file.write_all(b"\x03vorbis").unwrap();
        file.write_all(b"METADATA_BLOCK_PICTURE=").unwrap();
        file.write_all(encoded.as_bytes()).unwrap();
        file.write_all(&[0u8]).unwrap();
        drop(file);

        let picture_out = embedded_picture(&path).expect("OGG 封面");
        assert_eq!(picture_out, png);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn unrelated_file_has_no_cover() {
        let path = temp("none");
        File::create(&path)
            .unwrap()
            .write_all(b"RIFF....WAVE")
            .unwrap();
        assert!(embedded_picture(&path).is_none());
        let _ = std::fs::remove_file(&path);
    }
}
