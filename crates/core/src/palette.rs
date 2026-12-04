//! 8 色色板：固定流程的加权 k-means，结果稳定可重复。

use std::collections::BTreeSet;

use image::DynamicImage;

/// 颜色筛选的 RGB 欧氏距离阈值（分量平方和）。
pub(crate) const COLOR_MATCH_DISTANCE_SQ: i32 = 88 * 88;

const PALETTE_SIZE: usize = 8;
const SAMPLE_EDGE: u32 = 64;
const KMEANS_ITERATIONS: usize = 16;

/// 从图片提取最多 8 个 `#RRGGBB`；全透明或无像素时返回空。
pub(crate) fn extract(image: &DynamicImage) -> Vec<String> {
    let sample = if image.width().max(image.height()) > SAMPLE_EDGE {
        image.thumbnail(SAMPLE_EDGE, SAMPLE_EDGE)
    } else {
        image.clone()
    }
    .to_rgba8();
    let mut bins = vec![Bin::default(); 32 * 32 * 32];
    for pixel in sample.pixels() {
        let [r, g, b, a] = pixel.0;
        if a < 128 {
            continue;
        }
        let index = (((r >> 3) as usize) << 10) | (((g >> 3) as usize) << 5) | (b >> 3) as usize;
        let bin = &mut bins[index];
        bin.count += 1;
        bin.r += r as u64;
        bin.g += g as u64;
        bin.b += b as u64;
    }

    // 按桶下标顺序取出，保证与 HashMap 的随机顺序无关。
    let points: Vec<Point> = bins
        .iter()
        .enumerate()
        .filter(|(_, bin)| bin.count > 0)
        .map(|(index, bin)| {
            let count = bin.count as f64;
            Point {
                rgb: [
                    bin.r as f64 / count,
                    bin.g as f64 / count,
                    bin.b as f64 / count,
                ],
                weight: count,
                order: index,
            }
        })
        .collect();

    if points.is_empty() {
        return Vec::new();
    }
    if points.len() <= PALETTE_SIZE {
        let mut colors: Vec<(f64, String)> = points
            .iter()
            .map(|point| (point.weight, to_hex(point.rgb)))
            .collect();
        colors.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        return dedupe(colors);
    }

    let centroids = kmeans(&points);
    let mut colors: Vec<(f64, String)> = centroids
        .into_iter()
        .map(|cluster| (cluster.weight, to_hex(cluster.rgb)))
        .collect();
    colors.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    dedupe(colors)
}

#[derive(Clone, Default)]
struct Bin {
    count: u32,
    r: u64,
    g: u64,
    b: u64,
}

#[derive(Clone, Copy)]
struct Point {
    rgb: [f64; 3],
    weight: f64,
    order: usize,
}

#[derive(Clone, Copy)]
struct Cluster {
    rgb: [f64; 3],
    weight: f64,
}

fn kmeans(points: &[Point]) -> Vec<Cluster> {
    let mut centroids: Vec<[f64; 3]> = Vec::with_capacity(PALETTE_SIZE);
    // 第一个中心取权重最大的点；其余取「到已选中心最近距离² × sqrt(权重)」最大者。
    let seed = points
        .iter()
        .max_by(|a, b| {
            a.weight
                .total_cmp(&b.weight)
                .then_with(|| b.order.cmp(&a.order))
        })
        .expect("points 非空");
    centroids.push(seed.rgb);

    while centroids.len() < PALETTE_SIZE {
        let mut best: Option<(f64, usize)> = None;
        for point in points {
            let mut nearest = f64::INFINITY;
            for centroid in &centroids {
                nearest = nearest.min(distance_sq(point.rgb, *centroid));
            }
            let score = nearest * point.weight.sqrt();
            match best {
                Some((best_score, best_order)) => {
                    if score > best_score || (score == best_score && point.order < best_order) {
                        best = Some((score, point.order));
                    }
                }
                None => best = Some((score, point.order)),
            }
        }
        let Some((score, order)) = best else {
            break;
        };
        let point = points
            .iter()
            .find(|point| point.order == order)
            .expect("order 来自 points");
        if score <= f64::EPSILON {
            break;
        }
        centroids.push(point.rgb);
    }

    let mut weights = vec![0.0f64; centroids.len()];
    for _ in 0..KMEANS_ITERATIONS {
        let mut sums = vec![[0.0f64; 3]; centroids.len()];
        weights.fill(0.0);
        for point in points {
            let mut best = 0usize;
            let mut best_distance = f64::INFINITY;
            for (index, centroid) in centroids.iter().enumerate() {
                let distance = distance_sq(point.rgb, *centroid);
                if distance < best_distance {
                    best_distance = distance;
                    best = index;
                }
            }
            weights[best] += point.weight;
            sums[best][0] += point.rgb[0] * point.weight;
            sums[best][1] += point.rgb[1] * point.weight;
            sums[best][2] += point.rgb[2] * point.weight;
        }
        for (index, centroid) in centroids.iter_mut().enumerate() {
            if weights[index] > 0.0 {
                *centroid = [
                    sums[index][0] / weights[index],
                    sums[index][1] / weights[index],
                    sums[index][2] / weights[index],
                ];
            }
        }
    }

    centroids
        .into_iter()
        .zip(weights)
        .filter(|(_, weight)| *weight > 0.0)
        .map(|(rgb, weight)| Cluster { rgb, weight })
        .collect()
}

fn distance_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dr = a[0] - b[0];
    let dg = a[1] - b[1];
    let db = a[2] - b[2];
    dr * dr + dg * dg + db * db
}

fn to_hex(rgb: [f64; 3]) -> String {
    let r = rgb[0].round().clamp(0.0, 255.0) as u8;
    let g = rgb[1].round().clamp(0.0, 255.0) as u8;
    let b = rgb[2].round().clamp(0.0, 255.0) as u8;
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn dedupe(colors: Vec<(f64, String)>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(PALETTE_SIZE);
    let mut seen = BTreeSet::new();
    for (_, hex) in colors {
        if out.len() >= PALETTE_SIZE || !seen.insert(hex.clone()) {
            continue;
        }
        // 与已保留颜色过近的丢弃，避免八个几乎相同的色块。
        if out
            .iter()
            .any(|kept| color_distance_sq(kept, &hex).unwrap_or(i32::MAX) < 12 * 12)
        {
            continue;
        }
        out.push(hex);
    }
    out
}

/// 解析 `#RRGGBB`。
pub(crate) fn parse_hex(value: &str) -> Option<[i32; 3]> {
    let value = value.trim().trim_start_matches('#');
    if value.len() != 6 {
        return None;
    }
    let r = i32::from_str_radix(&value[0..2], 16).ok()?;
    let g = i32::from_str_radix(&value[2..4], 16).ok()?;
    let b = i32::from_str_radix(&value[4..6], 16).ok()?;
    Some([r, g, b])
}

/// 两个 `#RRGGBB` 的 RGB 距离平方。
pub(crate) fn color_distance_sq(a: &str, b: &str) -> Option<i32> {
    let a = parse_hex(a)?;
    let b = parse_hex(b)?;
    let dr = a[0] - b[0];
    let dg = a[1] - b[1];
    let db = a[2] - b[2];
    Some(dr * dr + dg * dg + db * db)
}
