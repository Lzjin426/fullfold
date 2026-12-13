//! Quiet 图库缩略排版用的图片像素尺寸头部解析。
//!
//! 只读文件头（几十字节到 128 KB，按格式而定），绝不整图解码：
//! 7,489 张图的仓库也要在几十毫秒内扫完。任何解析失败都返回 `None`，
//! 由调用方按 1:1 兜底，绝不让排版阻塞在坏文件上。

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// 需要整块读取头部的格式（AVIF/HEIC 的 ispe 常在第 64–128 KB）。
const PEEK_BYTES: usize = 128 * 1024;

/// 从路径读取图片像素尺寸；失败或未识别返回 `None`。
pub fn image_size(path: &Path) -> Option<(u32, u32)> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = vec![0u8; 64];
    let read = file.read(&mut head).ok()?;
    head.truncate(read);
    if head.len() < 16 {
        return None;
    }
    let mut magic = magic(&head);
    // SVG 的 `<svg …>` 标签常常越过 64 字节（XML 声明 / DOCTYPE）：补读 4 KB 再解析。
    if matches!(magic, Magic::Svg) {
        file.seek(SeekFrom::Start(0)).ok()?;
        let mut wide = vec![0u8; 4096];
        let n = file.read(&mut wide).ok()?;
        wide.truncate(n);
        head = wide;
    }
    // 64 字节里只有 XML 声明、没有 `<svg>` 的长头 SVG：按扩展名补读 4 KB。
    if matches!(magic, Magic::Other)
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
    {
        file.seek(SeekFrom::Start(0)).ok()?;
        let mut wide = vec![0u8; 4096];
        let n = file.read(&mut wide).ok()?;
        wide.truncate(n);
        if String::from_utf8_lossy(&wide).contains("<svg") {
            magic = Magic::Svg;
            head = wide;
        }
    }
    match magic {
        Magic::Png => png_size(&head),
        Magic::Gif => le16(&head, 6).zip(le16(&head, 8)),
        Magic::Bmp => bmp_size(&head),
        Magic::Jpeg => jpeg_size(&mut file),
        Magic::Webp => webp_size(&head),
        Magic::Tiff => tiff_size(&mut file, &head),
        Magic::Ico => ico_size(&head),
        Magic::Svg => svg_size(&head),
        Magic::IsoBmff => file
            .seek(SeekFrom::Start(0))
            .ok()
            .and_then(|_| {
                let mut all = Vec::new();
                file.by_ref().take(PEEK_BYTES as u64).read_to_end(&mut all).ok()?;
                ispe_size(&all)
            }),
        Magic::Other => None,
    }
    .filter(|(w, h)| *w > 0 && *h > 0)
}

enum Magic {
    Png,
    Jpeg,
    Gif,
    Webp,
    Bmp,
    Tiff,
    Ico,
    Svg,
    IsoBmff,
    Other,
}

fn magic(head: &[u8]) -> Magic {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Magic::Png
    } else if head.starts_with(b"\xff\xd8\xff") {
        Magic::Jpeg
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Magic::Gif
    } else if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        Magic::Webp
    } else if head.starts_with(b"BM") {
        Magic::Bmp
    } else if head.starts_with(b"II*\0") || head.starts_with(b"MM\0*") {
        Magic::Tiff
    } else if head.starts_with(b"\0\0\x01\0") {
        Magic::Ico
    } else if head.len() >= 12 && &head[4..8] == b"ftyp" {
        Magic::IsoBmff
    } else {
        // SVG 可能带 BOM / XML 声明 / 注释，取前若干字节找 `<svg`。
        let text = String::from_utf8_lossy(&head[..head.len().min(4096)]);
        if text.contains("<svg") || text.trim_start().starts_with("<?xml") {
            Magic::Svg
        } else {
            Magic::Other
        }
    }
}

fn png_size(head: &[u8]) -> Option<(u32, u32)> {
    // 8 字节签名 + 4 字节长度 + "IHDR" + 宽高各 4 字节大端。
    if head.len() < 24 || &head[12..16] != b"IHDR" {
        return None;
    }
    Some((be32(head, 16)?, be32(head, 20)?))
}

fn bmp_size(head: &[u8]) -> Option<(u32, u32)> {
    if head.len() < 26 {
        return None;
    }
    let w = i32::from_le_bytes(head.get(18..22)?.try_into().ok()?) as i64;
    let h = i32::from_le_bytes(head.get(22..26)?.try_into().ok()?).unsigned_abs() as i64;
    (w > 0 && h > 0).then_some((w as u32, h as u32))
}

fn webp_size(head: &[u8]) -> Option<(u32, u32)> {
    if head.len() < 30 {
        return None;
    }
    match &head[12..16] {
        b"VP8 " => {
            // 帧头：3 字节帧标签 + 9D 01 2A 起始码，随后 14 位宽 / 14 位高（小端）。
            if head.get(23..26) != Some(b"\x9d\x01\x2a") {
                return None;
            }
            let w = le16(head, 26)? & 0x3fff;
            let h = le16(head, 28)? & 0x3fff;
            Some((w as u32, h as u32))
        }
        b"VP8L" => {
            // 0x2F 签名 + 14 位 (宽-1) + 14 位 (高-1)。
            let b = head.get(21..25)?;
            let bits = u32::from_le_bytes(b.try_into().ok()?);
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8X" => {
            // 4 字节 flags + 3 字节 (宽-1) + 3 字节 (高-1)，小端。
            let w = le24(head, 24)? + 1;
            let h = le24(head, 27)? + 1;
            Some((w, h))
        }
        _ => None,
    }
}

fn ico_size(head: &[u8]) -> Option<(u32, u32)> {
    // 首个目录项：宽/高各 1 字节，0 表示 256。
    let w = *head.get(6)? as u32;
    let h = *head.get(7)? as u32;
    Some((
        if w == 0 { 256 } else { w },
        if h == 0 { 256 } else { h },
    ))
}

fn tiff_size(file: &mut std::fs::File, head: &[u8]) -> Option<(u32, u32)> {
    let big = head.starts_with(b"MM\0*");
    let rd16 = |b: &[u8], at: usize| -> Option<u16> {
        let raw: [u8; 2] = b.get(at..at + 2)?.try_into().ok()?;
        Some(if big { u16::from_be_bytes(raw) } else { u16::from_le_bytes(raw) })
    };
    let rd32 = |b: &[u8], at: usize| -> Option<u32> {
        let raw: [u8; 4] = b.get(at..at + 4)?.try_into().ok()?;
        Some(if big { u32::from_be_bytes(raw) } else { u32::from_le_bytes(raw) })
    };
    let ifd = rd32(head, 4)? as u64;
    file.seek(SeekFrom::Start(ifd)).ok()?;
    let mut count_raw = [0u8; 2];
    file.read_exact(&mut count_raw).ok()?;
    let count = (if big {
        u16::from_be_bytes(count_raw)
    } else {
        u16::from_le_bytes(count_raw)
    })
    .min(512);
    let mut entry = [0u8; 12];
    let mut size: Option<(u32, u32)> = None;
    let mut width = 0u32;
    let mut height = 0u32;
    for _ in 0..count {
        if file.read_exact(&mut entry).is_err() {
            break;
        }
        let tag = rd16(&entry, 0)?;
        if tag != 0x0100 && tag != 0x0101 {
            continue;
        }
        let kind = rd16(&entry, 2)?;
        let value = match kind {
            3 => rd16(&entry, 8)? as u32,
            4 => rd32(&entry, 8)?,
            _ => continue,
        };
        if tag == 0x0100 {
            width = value;
        } else {
            height = value;
        }
        if width > 0 && height > 0 {
            size = Some((width, height));
            break;
        }
    }
    size
}

fn svg_size(head: &[u8]) -> Option<(u32, u32)> {
    let text = String::from_utf8_lossy(head);
    let tag_start = text.find("<svg")?;
    let tag_end = text[tag_start..].find('>').map(|i| tag_start + i)?;
    let tag = &text[tag_start..tag_end];
    let attr = |name: &str| -> Option<String> {
        let key = format!("{name}=");
        let mut at = 0usize;
        while let Some(pos) = tag[at..].find(&key) {
            let start = at + pos + key.len();
            let quote = tag.as_bytes().get(start).copied()?;
            if quote == b'"' || quote == b'\'' {
                let value_start = start + 1;
                let value_end = tag[value_start..].find(quote as char)? + value_start;
                return Some(tag[value_start..value_end].to_string());
            }
            at = start;
        }
        None
    };
    let number = |raw: &str| -> Option<f32> {
        let digits: String = raw
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        digits.parse::<f32>().ok().filter(|v| *v > 0.0)
    };
    if let (Some(w), Some(h)) = (attr("width"), attr("height")) {
        if let (Some(w), Some(h)) = (number(&w), number(&h)) {
            return Some((w.round() as u32, h.round() as u32));
        }
    }
    // 回退 viewBox="minx miny w h"。
    let view = attr("viewBox")?;
    let parts: Vec<f32> = view
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter_map(|p| p.parse::<f32>().ok())
        .collect();
    (parts.len() == 4 && parts[2] > 0.0 && parts[3] > 0.0)
        .then_some((parts[2].round() as u32, parts[3].round() as u32))
}

/// ISO BMFF（AVIF / HEIC）：在 `meta` 里找像素纵横比来源 `ispe` 盒子。
fn ispe_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut from = 0usize;
    while let Some(pos) = bytes[from..].windows(4).position(|w| w == b"ispe") {
        let at = from + pos + 4;
        // 版本 1 字节 + flags 3 字节之后是宽高各 4 字节大端。
        if let (Some(w), Some(h)) = (be32(bytes, at + 4), be32(bytes, at + 8)) {
            if w > 0 && h > 0 {
                return Some((w, h));
            }
        }
        from = at;
    }
    None
}

fn jpeg_size(file: &mut std::fs::File) -> Option<(u32, u32)> {
    file.seek(SeekFrom::Start(2)).ok()?;
    let mut marker = [0u8; 2];
    for _ in 0..96 {
        if file.read_exact(&mut marker).is_err() {
            return None;
        }
        if marker[0] != 0xFF {
            continue;
        }
        let code = marker[1];
        if code == 0xDA {
            // 进入扫描数据区：后面不再有尺寸段。
            return None;
        }
        // 填充分隔符。
        if code == 0xFF || code == 0x01 || (0xD0..=0xD8).contains(&code) {
            file.seek(SeekFrom::Current(-1)).ok()?;
            continue;
        }
        let len = {
            let mut raw = [0u8; 2];
            file.read_exact(&mut raw).ok()?;
            u16::from_be_bytes(raw) as u64
        };
        if len < 2 {
            return None;
        }
        if matches!(
            code,
            0xC0 | 0xC1 | 0xC2 | 0xC3 | 0xC5 | 0xC6 | 0xC7 | 0xC9 | 0xCA | 0xCB | 0xCD | 0xCE | 0xCF
        ) {
            let mut sof = [0u8; 5];
            file.read_exact(&mut sof).ok()?;
            let h = u16::from_be_bytes([sof[1], sof[2]]) as u32;
            let w = u16::from_be_bytes([sof[3], sof[4]]) as u32;
            return (w > 0 && h > 0).then_some((w, h));
        }
        file.seek(SeekFrom::Current(len as i64 - 2)).ok()?;
    }
    None
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn le16(bytes: &[u8], at: usize) -> Option<u32> {
    let raw: [u8; 2] = bytes.get(at..at + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(raw) as u32)
}

fn le24(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at + 3)?;
    Some(u32::from(b[0]) | (u32::from(b[1]) << 8) | (u32::from(b[2]) << 16))
}
