//! EXIF 读取与方向校正；任何读取失败都退化为空字段，不向界面报错。

use std::fs::File;
use std::io::{BufReader, Cursor};
use std::path::Path;

use exif::{In, Reader, Tag, Value};
use image::DynamicImage;

use crate::api::Exif;

/// 读不到 EXIF 时返回全空字段。
pub(crate) fn read_exif(path: &Path) -> Exif {
    let opened = File::open(path).ok();
    let Some(file) = opened else {
        return empty();
    };
    read_from(BufReader::new(file))
}

fn read_from<R: std::io::BufRead + std::io::Seek>(mut reader: R) -> Exif {
    let Ok(exif) = Reader::new().read_from_container(&mut reader) else {
        return empty();
    };

    let camera = match (ascii(&exif, Tag::Make), ascii(&exif, Tag::Model)) {
        (Some(make), Some(model)) => {
            let make = make.trim();
            let model = model.trim();
            if model.to_lowercase().starts_with(&make.to_lowercase()) {
                Some(model.to_string())
            } else if make.is_empty() {
                Some(model.to_string())
            } else if model.is_empty() {
                Some(make.to_string())
            } else {
                Some(format!("{make} {model}"))
            }
        }
        (None, model) => model,
        (make, None) => make,
    };

    Exif {
        camera,
        lens: ascii(&exif, Tag::LensModel),
        taken_at: ascii(&exif, Tag::DateTimeOriginal).and_then(|value| format_taken_at(&value)),
        iso: integer(&exif, Tag::PhotographicSensitivity).map(|value| value as u32),
        aperture: rational(&exif, Tag::FNumber).map(|value| format!("f/{}", trim_float(value, 1))),
        shutter: rational(&exif, Tag::ExposureTime).and_then(format_shutter),
        focal: rational(&exif, Tag::FocalLength)
            .map(|value| format!("{} mm", trim_float(value, 0))),
    }
}

fn empty() -> Exif {
    Exif {
        camera: None,
        lens: None,
        taken_at: None,
        iso: None,
        aperture: None,
        shutter: None,
        focal: None,
    }
}

/// 按 tag 编号查找，兼容厂商把同一编号写在 Tiff / Exif 不同上下文的情况。
fn find_field<'a>(exif: &'a exif::Exif, tag: Tag) -> Option<&'a exif::Field> {
    exif.get_field(tag, In::PRIMARY).or_else(|| {
        exif.fields()
            .find(|field| field.tag.number() == tag.number())
    })
}

fn ascii(exif: &exif::Exif, tag: Tag) -> Option<String> {
    let field = find_field(exif, tag)?;
    match &field.value {
        Value::Ascii(values) => values.first().map(|value| {
            String::from_utf8_lossy(value)
                .trim_end_matches('\0')
                .trim()
                .to_string()
        }),
        _ => None,
    }
    .filter(|value| !value.is_empty())
}

fn integer(exif: &exif::Exif, tag: Tag) -> Option<u32> {
    let field = find_field(exif, tag)?;
    match &field.value {
        Value::Short(values) => values.first().map(|value| *value as u32),
        Value::Long(values) => values.first().copied(),
        Value::Rational(values) => values.first().map(|value| {
            if value.denom == 0 {
                0
            } else {
                (value.num as f64 / value.denom as f64).round() as u32
            }
        }),
        _ => None,
    }
}

fn rational(exif: &exif::Exif, tag: Tag) -> Option<f64> {
    let field = find_field(exif, tag)?;
    match &field.value {
        Value::Rational(values) => values.first().and_then(|value| {
            if value.denom == 0 {
                None
            } else {
                Some(value.num as f64 / value.denom as f64)
            }
        }),
        Value::SRational(values) => values.first().and_then(|value| {
            if value.denom == 0 {
                None
            } else {
                Some(value.num as f64 / value.denom as f64)
            }
        }),
        _ => None,
    }
}

fn format_taken_at(value: &str) -> Option<String> {
    // "2026:10:07 15:55:00" -> "2026-10-07 15:55"
    let value = value.trim();
    if value.len() < 16 {
        return None;
    }
    let mut chars: Vec<char> = value.chars().collect();
    if chars.get(4) != Some(&':') || chars.get(7) != Some(&':') {
        return None;
    }
    chars[4] = '-';
    chars[7] = '-';
    let result: String = chars.into_iter().take(16).collect();
    Some(result)
}

fn format_shutter(seconds: f64) -> Option<String> {
    if !seconds.is_finite() || seconds <= 0.0 {
        return None;
    }
    if seconds >= 1.0 {
        Some(format!("{} s", trim_float(seconds, 1)))
    } else {
        let denominator = (1.0 / seconds).round().max(1.0);
        Some(format!("1/{} s", denominator as u64))
    }
}

fn trim_float(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    if let Some(stripped) = text.strip_suffix(".0") {
        stripped.to_string()
    } else {
        text
    }
}

/// 读取方向标记；失败返回 1（正常）。
pub(crate) fn orientation(path: &Path) -> u32 {
    File::open(path)
        .ok()
        .and_then(|file| {
            Reader::new()
                .read_from_container(&mut BufReader::new(file))
                .ok()
        })
        .map(|exif| orientation_of(&exif))
        .unwrap_or(1)
}

/// 从内存字节读取方向标记；失败返回 1（正常）。
pub(crate) fn orientation_bytes(bytes: &[u8]) -> u32 {
    Reader::new()
        .read_from_container(&mut Cursor::new(bytes))
        .map(|exif| orientation_of(&exif))
        .unwrap_or(1)
}

fn orientation_of(exif: &exif::Exif) -> u32 {
    find_field(exif, Tag::Orientation)
        .and_then(|field| match &field.value {
            Value::Short(values) => values.first().copied().map(u32::from),
            _ => None,
        })
        .filter(|value| (1..=8).contains(value))
        .unwrap_or(1)
}

/// 按 EXIF 方向旋转/镜像。
pub(crate) fn apply_orientation(image: DynamicImage, orientation: u32) -> DynamicImage {
    match orientation {
        2 => image.fliph(),
        3 => image.rotate180(),
        4 => image.flipv(),
        5 => image.rotate90().fliph(),
        6 => image.rotate90(),
        7 => image.rotate270().fliph(),
        8 => image.rotate270(),
        _ => image,
    }
}
