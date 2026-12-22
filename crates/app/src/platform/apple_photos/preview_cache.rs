//! Apple 高清预览缓存文件的分辨率校验与最小 JPEG 头解析（跨平台纯文件头逻辑）。

/// 预览目标默认最长边（原图尺寸缺失/无效时的兜底目标）。
pub(crate) const DEFAULT_PREVIEW_TARGET_MAX_DIM: u32 = 1024;
/// 预览目标最长边上限。
pub(crate) const MAX_PREVIEW_TARGET_MAX_DIM: u32 = 4096;

/// 未考虑原图尺寸时的预览目标规则（下限 1024、上限 4096）。
pub(crate) fn expected_preview_max_dim(width: u32, height: u32) -> u32 {
    width
        .max(height)
        .max(DEFAULT_PREVIEW_TARGET_MAX_DIM)
        .min(MAX_PREVIEW_TARGET_MAX_DIM)
}

/// 预览生成与校验共用的期望最长边：
/// - 有效正尺寸：PhotoKit / 合成预览都不会放大小原图，目标边不得超过原图最长边；
/// - 任一维为 0/无效：统一回退默认目标 1024（不能拿另一维的大值当目标，否则生成端
///   无法达成、校验端会循环删除重建）。
pub(crate) fn expected_preview_target_max_dim(width: u32, height: u32) -> u32 {
    if width == 0 || height == 0 {
        return DEFAULT_PREVIEW_TARGET_MAX_DIM;
    }
    expected_preview_max_dim(width, height).min(width.max(height))
}

/// 最小 JPEG 尺寸读取（只顺序读取 SOF 段，不整文件解码、不引入额外依赖）。
/// 返回 `None` 表示文件缺失、非 JPEG 或头损坏。
pub(crate) fn jpeg_dimensions(path: &std::path::Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut reader = std::io::BufReader::new(file);
    let mut pair = [0u8; 2];
    reader.read_exact(&mut pair).ok()?;
    if pair != [0xFF, 0xD8] {
        return None;
    }
    loop {
        // 定位下一个真正的段标记（跳过填充字节与损坏字节）。
        let mut byte = [0u8; 1];
        loop {
            reader.read_exact(&mut byte).ok()?;
            if byte[0] == 0xFF {
                break;
            }
        }
        let mut marker = byte[0];
        while marker == 0xFF {
            reader.read_exact(&mut byte).ok()?;
            marker = byte[0];
        }
        match marker {
            // 无长度字段的独立标记：SOI / TEM / RSTn / 填充。
            0x00 | 0x01 | 0xD8 | 0xD0..=0xD7 => continue,
            // 图像数据开始 / 结束：扫描前尚未遇到 SOF，无法读取尺寸。
            0xD9 | 0xDA => return None,
            _ => {}
        }
        let mut length = [0u8; 2];
        reader.read_exact(&mut length).ok()?;
        let segment_len = u16::from_be_bytes(length) as usize;
        if segment_len < 2 {
            return None;
        }
        let is_sof = matches!(
            marker,
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
        );
        if is_sof {
            let mut head = [0u8; 5];
            reader.read_exact(&mut head).ok()?;
            let height = u16::from_be_bytes([head[1], head[2]]) as u32;
            let width = u16::from_be_bytes([head[3], head[4]]) as u32;
            return (width > 0 && height > 0).then_some((width, height));
        }
        let skip = (segment_len - 2) as u64;
        let mut skipped = 0u64;
        let mut sink = [0u8; 1024];
        while skipped < skip {
            let want = (skip - skipped).min(sink.len() as u64) as usize;
            reader.read_exact(&mut sink[..want]).ok()?;
            skipped += want as u64;
        }
    }
}

/// 已存在的预览文件是否满足当前原图分辨率要求（最长边 ≥ 目标 95%）：
/// 小原图按原尺寸复用，不被 1024 下限误判为低清；旧版本/异常降级留下的
/// 512/384 等低清预览仍会被拒绝。仅做文件头读取，不触网。
pub(crate) fn preview_cache_reusable(
    path: &std::path::Path,
    width: u32,
    height: u32,
) -> bool {
    if !path.is_file() {
        return false;
    }
    let expected = expected_preview_target_max_dim(width, height) as f64;
    let Some((w, h)) = jpeg_dimensions(path) else {
        return false;
    };
    (w.max(h) as f64) >= expected * 0.95
}

/// 复用前校验预览缓存：达标返回 `true` 原样复用；已存在但低清/损坏时删除并返回
/// `false` 触发重新生成；不存在也返回 `false`。`request_apple_preview_inner` 与
/// 对照窗共用同一条校验规则。
pub(crate) fn reuse_or_discard_preview_cache(
    path: &std::path::Path,
    width: u32,
    height: u32,
) -> bool {
    if preview_cache_reusable(path, width, height) {
        return true;
    }
    if path.is_file() {
        let _ = std::fs::remove_file(path);
    }
    false
}

