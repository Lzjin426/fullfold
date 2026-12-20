//! 主色提取：OKLab 感知聚类 + 中性色过滤 + 主导占比门槛，结果稳定可重复。
//!
//! 算法要点：
//! 1. 缩略采样后逐像素转到 OKLab；纯白 / 近白、纯黑 / 近黑、低饱和灰底色归入
//!    中性色带（白 / 灰 / 黑），不参与有彩色聚类，避免白底截图里的轻微偏色污染判定。
//! 2. 仅用有彩色像素做固定种子的加权 k-means（OKLab 欧氏距离，确定性初始化），
//!    聚类中心须满足彩度门槛，且占整图不透明像素比例达到主导门槛；白底占比较高时
//!    提高门槛，防止流程图 / 文字截图里的小面积彩色被当成主色。
//! 3. 中性色按明度分白 / 灰 / 黑三带，各带占比达标才输出代表灰阶，供白 / 灰 / 黑
//!    语义筛选；与有彩色条目在索引里通过 `kind` 严格区分。
//!
//! 模型、索引与筛选查询共用 [`crate::color`] 的 OKLab 判定；[`VERSION`] 随算法
//! 变更递增，旧条目由后台静默分批重算。

use image::DynamicImage;

use crate::color::{self, CLUSTER_CHROMA_MIN};

/// 主色元数据算法版本；`item.json` 的 `palette_version` 低于此值的条目由后台重算。
pub(crate) const VERSION: u32 = 2;

const MAX_COLORS: usize = 8;
const SAMPLE_EDGE: u32 = 64;
const CHROMATIC_K: usize = 8;
const KMEANS_ITERATIONS: usize = 12;
/// 一般图片中单个有彩色簇的最低整图占比。
const MIN_CHROMATIC_SHARE: f64 = 0.12;
/// 近白底色占比达到该值视为白底图（截图 / 文档 / 白底流程图）。
const LIGHT_BG_SHARE: f64 = 0.55;
/// 白底图中单个有彩色簇的最低整图占比：排除小型图标 / 线框，仅保留真正大面积色块。
const LIGHT_BG_MIN_CHROMATIC_SHARE: f64 = 0.25;
/// 中性色带（白 / 灰 / 黑）的最低整图占比。
const MIN_NEUTRAL_SHARE: f64 = 0.18;
/// 有彩色簇去重：OKLab 距离小于该值视为同一色。
const CHROMATIC_DEDUPE_DISTANCE_SQ: f64 = 0.04 * 0.04;

/// 从图片提取最多 8 个主色 `#RRGGBB`；全透明或无像素时返回空。
pub(crate) fn extract(image: &DynamicImage) -> Vec<String> {
    let sample = if image.width().max(image.height()) > SAMPLE_EDGE {
        image.thumbnail(SAMPLE_EDGE, SAMPLE_EDGE)
    } else {
        image.clone()
    }
    .to_rgba8();

    let mut total = 0usize;
    let mut chromatic: Vec<[f64; 3]> = Vec::new();
    let mut neutral = [NeutralBand::default(); 3];
    let mut light_bg = 0usize;

    for pixel in sample.pixels() {
        let [r, g, b, a] = pixel.0;
        if a < 128 {
            continue;
        }
        total += 1;
        let lab = color::rgb_to_oklab([r, g, b]);
        let (l, chroma, _hue) = color::oklab_to_lch(lab);
        if color::is_neutral_oklab(l, chroma) {
            if l >= 0.80 {
                light_bg += 1;
            }
            let band_ix = if l >= 0.80 {
                0
            } else if l <= 0.25 {
                2
            } else {
                1
            };
            let band = &mut neutral[band_ix];
            band.count += 1;
            band.sum_l += l;
        } else {
            chromatic.push(lab);
        }
    }
    if total == 0 {
        return Vec::new();
    }
    let total_f = total as f64;
    let mut entries: Vec<Candidate> = Vec::new();

    if !chromatic.is_empty() {
        let light_bg_share = light_bg as f64 / total_f;
        let min_share = if light_bg_share >= LIGHT_BG_SHARE {
            LIGHT_BG_MIN_CHROMATIC_SHARE
        } else {
            MIN_CHROMATIC_SHARE
        };
        for cluster in kmeans(&chromatic) {
            let share = cluster.count as f64 / total_f;
            if share < min_share {
                continue;
            }
            let (l, chroma, _hue) = color::oklab_to_lch(cluster.lab);
            if chroma < CLUSTER_CHROMA_MIN || l <= 0.05 || l >= 0.985 {
                continue;
            }
            let rgb = color::oklab_to_rgb(cluster.lab);
            let entry = color::classify_rgb(rgb);
            if !entry.chromatic {
                continue;
            }
            let kept_close = entries.iter().any(|kept| {
                kept.lab.is_some_and(|lab| {
                    color::oklab_distance_sq(lab, cluster.lab) < CHROMATIC_DEDUPE_DISTANCE_SQ
                })
            });
            if kept_close {
                continue;
            }
            entries.push(Candidate {
                hex: color::rgb_to_hex(rgb),
                share,
                lab: Some(cluster.lab),
            });
        }
    }

    for band in neutral {
        if band.count == 0 {
            continue;
        }
        let share = band.count as f64 / total_f;
        if share < MIN_NEUTRAL_SHARE {
            continue;
        }
        let mean_l = band.sum_l / band.count as f64;
        let hex = color::oklab_achromatic_hex(mean_l);
        if entries.iter().any(|kept| kept.hex.eq_ignore_ascii_case(&hex)) {
            continue;
        }
        entries.push(Candidate {
            hex,
            share,
            lab: None,
        });
    }

    entries.sort_by(|a, b| b.share.total_cmp(&a.share).then_with(|| a.hex.cmp(&b.hex)));
    entries.truncate(MAX_COLORS);
    entries.into_iter().map(|entry| entry.hex).collect()
}

#[derive(Default, Clone, Copy)]
struct NeutralBand {
    count: usize,
    sum_l: f64,
}

struct Candidate {
    hex: String,
    share: f64,
    /// 有彩色簇的 OKLab 中心；中性条目为 `None`（不参与有彩色去重）。
    lab: Option<[f64; 3]>,
}

struct Cluster {
    lab: [f64; 3],
    count: usize,
}

/// 固定种子的加权 k-means：首个中心取均值，后续取离已有中心最远的像素，
/// 迭代过程与并列打破规则完全确定，保证同图每次提取结果一致。
fn kmeans(points: &[[f64; 3]]) -> Vec<Cluster> {
    if points.is_empty() {
        return Vec::new();
    }
    let k = CHROMATIC_K.min(points.len());
    let mut centroids: Vec<[f64; 3]> = Vec::with_capacity(k);
    let mut mean = [0.0f64; 3];
    for point in points {
        for channel in 0..3 {
            mean[channel] += point[channel];
        }
    }
    for value in &mut mean {
        *value /= points.len() as f64;
    }
    centroids.push(mean);

    while centroids.len() < k {
        let mut best_distance = -1.0f64;
        let mut best_index = 0usize;
        for (index, point) in points.iter().enumerate() {
            let nearest = centroids
                .iter()
                .map(|centroid| color::oklab_distance_sq(*point, *centroid))
                .fold(f64::INFINITY, f64::min);
            if nearest > best_distance {
                best_distance = nearest;
                best_index = index;
            }
        }
        if best_distance <= 1e-12 {
            break;
        }
        centroids.push(points[best_index]);
    }

    for _ in 0..KMEANS_ITERATIONS {
        let mut sums = vec![[0.0f64; 3]; centroids.len()];
        let mut counts = vec![0usize; centroids.len()];
        for point in points {
            let mut best = 0usize;
            let mut best_distance = f64::INFINITY;
            for (ci, centroid) in centroids.iter().enumerate() {
                let distance = color::oklab_distance_sq(*point, *centroid);
                if distance < best_distance {
                    best_distance = distance;
                    best = ci;
                }
            }
            counts[best] += 1;
            for channel in 0..3 {
                sums[best][channel] += point[channel];
            }
        }
        for (ci, centroid) in centroids.iter_mut().enumerate() {
            if counts[ci] > 0 {
                for channel in 0..3 {
                    centroid[channel] = sums[ci][channel] / counts[ci] as f64;
                }
            }
        }
    }

    // 以收敛后的中心重新归属一次，统计各簇像素数。
    let mut counts = vec![0usize; centroids.len()];
    for point in points {
        let mut best = 0usize;
        let mut best_distance = f64::INFINITY;
        for (ci, centroid) in centroids.iter().enumerate() {
            let distance = color::oklab_distance_sq(*point, *centroid);
            if distance < best_distance {
                best_distance = distance;
                best = ci;
            }
        }
        counts[best] += 1;
    }
    centroids
        .into_iter()
        .zip(counts)
        .filter(|(_, count)| *count > 0)
        .map(|(lab, count)| Cluster { lab, count })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, Rgba, RgbaImage};

    fn solid(width: u32, height: u32, rgb: [u8; 3]) -> DynamicImage {
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            width,
            height,
            Rgba([rgb[0], rgb[1], rgb[2], 255]),
        ))
    }

    fn fill_rect(image: &mut RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32, rgba: [u8; 4]) {
        for y in y0..y1.min(image.height()) {
            for x in x0..x1.min(image.width()) {
                image.put_pixel(x, y, Rgba(rgba));
            }
        }
    }

    /// 白底文字截图：白底 + 细黑字线与浅灰分隔线。
    fn white_text_screenshot() -> DynamicImage {
        let mut canvas = RgbaImage::from_pixel(240, 160, Rgba([250, 250, 250, 255]));
        for line in 0..12 {
            let y = 10 + line * 12;
            for x in 16..(200 - (line % 5) * 18) {
                if (x / 5) % 3 != 0 {
                    fill_rect(&mut canvas, x, y, x + 2, y + 2, [24, 24, 26, 255]);
                }
            }
        }
        DynamicImage::ImageRgba8(canvas)
    }

    /// 白底流程图：白底、黑线、若干个小型彩色框（合计约 10% 面积）。
    fn white_flowchart() -> DynamicImage {
        let mut canvas = RgbaImage::from_pixel(320, 220, Rgba([252, 252, 252, 255]));
        let colors = [
            [38, 166, 108, 255],
            [37, 99, 235, 255],
            [245, 107, 21, 255],
        ];
        for row in 0..3u32 {
            let y = 20 + row * 64;
            for col in 0..3u32 {
                let x = 24 + col * 96;
                let color = colors[((row + col) as usize) % colors.len()];
                // 每块 34×22，共 9 块 ≈ 6732 / 70400 ≈ 9.6%。
                fill_rect(&mut canvas, x, y, x + 34, y + 22, color);
                fill_rect(&mut canvas, x + 6, y + 6, x + 28, y + 8, [20, 20, 20, 255]);
            }
        }
        DynamicImage::ImageRgba8(canvas)
    }

    /// 灰度照片感渐变：从黑到白多段灰度加轻微噪声（无彩色）。
    fn black_and_white_photo() -> DynamicImage {
        let mut canvas = RgbaImage::from_pixel(180, 120, Rgba([0, 0, 0, 255]));
        for y in 0..120 {
            for x in 0..180 {
                let wave = ((x as f32 / 180.0) * std::f32::consts::PI).sin();
                let base = (y as f32 / 120.0 * 200.0 + wave * 40.0).clamp(0.0, 255.0);
                let v = (base + ((x * 7 + y * 13) % 5) as f32 - 2.0).clamp(0.0, 255.0) as u8;
                canvas.put_pixel(x, y, Rgba([v, v, v, 255]));
            }
        }
        DynamicImage::ImageRgba8(canvas)
    }

    fn assert_no_chromatic_match(palette: &[String], label: &str) {
        for preset in [
            "#E5484D", "#F76B15", "#E5B516", "#26A66C", "#12A8C4", "#2563EB", "#8B5CF6",
            "#E94898", "#8D491F",
        ] {
            assert!(
                !color::palette_matches_query(palette, preset),
                "{label} 不应命中有彩色 {preset}，实际色板：{palette:?}"
            );
        }
    }

    #[test]
    fn solid_primary_images_map_to_matching_families() {
        let cases = [
            ([229, 72, 77], "#E5484D"),
            ([247, 107, 25], "#F76B15"),
            ([229, 181, 22], "#E5B516"),
            ([38, 166, 108], "#26A66C"),
            ([18, 168, 196], "#12A8C4"),
            ([37, 99, 235], "#2563EB"),
            ([139, 92, 246], "#8B5CF6"),
            ([233, 72, 152], "#E94898"),
            ([141, 73, 31], "#8D491F"),
        ];
        for (rgb, query) in cases {
            let palette = extract(&solid(40, 40, rgb));
            assert!(!palette.is_empty(), "{query} 纯色图应有主色");
            assert!(
                color::palette_matches_query(&palette, query),
                "纯色图应命中自身色系 {query}，实际色板：{palette:?}"
            );
        }
    }

    #[test]
    fn white_text_screenshot_is_achromatic_and_matches_white() {
        let palette = extract(&white_text_screenshot());
        assert!(!palette.is_empty(), "白底截图应保留中性主色");
        assert_no_chromatic_match(&palette, "白底文字截图");
        assert!(
            color::palette_matches_query(&palette, "#F5F5F5"),
            "白底截图应命中白色，实际色板：{palette:?}"
        );
        assert!(
            !color::palette_matches_query(&palette, "#737378"),
            "白底文字截图不应因抗锯齿灰边命中灰色，实际色板：{palette:?}"
        );
    }

    #[test]
    fn white_flowchart_colored_boxes_do_not_become_chromatic_primary() {
        let palette = extract(&white_flowchart());
        assert!(!palette.is_empty());
        assert_no_chromatic_match(&palette, "白底流程图");
        assert!(color::palette_matches_query(&palette, "#F5F5F5"));
    }

    #[test]
    fn black_and_white_photo_has_no_chromatic_primary_and_matches_gray() {
        let palette = extract(&black_and_white_photo());
        assert!(!palette.is_empty());
        assert_no_chromatic_match(&palette, "黑白照");
        assert!(
            color::palette_matches_query(&palette, "#737378"),
            "黑白照应命中灰色，实际色板：{palette:?}"
        );
    }

    #[test]
    fn gray_background_image_is_neutral_only() {
        let palette = extract(&solid(64, 64, [128, 128, 128]));
        assert!(!palette.is_empty());
        assert_no_chromatic_match(&palette, "灰底图");
        assert!(color::palette_matches_query(&palette, "#737378"));
        assert!(!color::palette_matches_query(&palette, "#F5F5F5"));
    }

    #[test]
    fn near_white_warm_cast_is_filtered_out_of_chromatic() {
        let palette = extract(&solid(48, 48, [250, 246, 238]));
        assert!(!palette.is_empty());
        assert_no_chromatic_match(&palette, "轻微偏色近白图");
        assert!(color::palette_matches_query(&palette, "#F5F5F5"));
    }

    #[test]
    fn multi_color_blocks_match_their_own_families() {
        let mut canvas = RgbaImage::from_pixel(160, 80, Rgba([0, 0, 0, 255]));
        fill_rect(&mut canvas, 0, 0, 80, 80, [229, 72, 77, 255]); // red
        fill_rect(&mut canvas, 80, 0, 160, 80, [37, 99, 235, 255]); // blue
        let palette = extract(&DynamicImage::ImageRgba8(canvas));
        assert!(color::palette_matches_query(&palette, "#E5484D"));
        assert!(color::palette_matches_query(&palette, "#2563EB"));
        assert!(!color::palette_matches_query(&palette, "#26A66C"));
        assert!(!color::palette_matches_query(&palette, "#737378"));
    }

    #[test]
    fn fully_transparent_image_returns_empty_palette() {
        let canvas = RgbaImage::from_pixel(32, 32, Rgba([255, 0, 0, 0]));
        let palette = extract(&DynamicImage::ImageRgba8(canvas));
        assert!(palette.is_empty());
    }

    #[test]
    fn extraction_is_deterministic() {
        let image = white_flowchart();
        assert_eq!(extract(&image), extract(&image));
    }

    #[test]
    fn light_background_thresholds_keep_tiny_accents_out() {
        // 白底上 12% 的纯色块：低于白底图 25% 门槛，不应成为有彩色主色。
        let mut canvas = RgbaImage::from_pixel(100, 100, Rgba([250, 250, 250, 255]));
        fill_rect(&mut canvas, 0, 0, 100, 12, [38, 166, 108, 255]);
        let palette = extract(&DynamicImage::ImageRgba8(canvas));
        assert_no_chromatic_match(&palette, "白底小面积色块");
        assert!(color::palette_matches_query(&palette, "#F5F5F5"));
        // 饱和近黑 / 近白同样视为中性。
        assert!(color::is_neutral_oklab(0.06, 0.03));
        assert!(color::is_neutral_oklab(0.985, 0.05));
        assert!(!color::is_neutral_oklab(color::NEAR_WHITE_L + 0.01, 0.2));
        assert!(!color::is_neutral_oklab(color::NEAR_BLACK_L - 0.01, 0.2));
    }
}
