//! 瀑布流侧栏收起/展开稳定性回归：
//! 考卷 1：同列数缩放零跳列；考卷 2：过渡帧一次落目标态、长图零来回横跳。

use crate::masonry::{
    card_aspect, gallery_grid_metrics, layout_sidebar_width, waterfall_cards, GridMetrics,
};
use crate::{CardPos, GRID_GAP, SIDEBAR_W, TOP_SAFE_H};

const WINDOW_W: f32 = 1267.0;
const TILE_SCALE: f32 = 215.0;
/// 收件箱 9 张真实尺寸素材（含第 6 张竖版长图）。
const DIMS: [(u32, u32); 9] = [
    (1440, 960),
    (1280, 720),
    (1242, 829),
    (1366, 768),
    (1600, 900),
    (1080, 2400),
    (4032, 3024),
    (3024, 2016),
    (1920, 1280),
];
const TALL_IX: usize = 5;

fn aspects() -> Vec<f32> {
    DIMS.iter().map(|&(w, h)| card_aspect(w, h)).collect()
}

fn columns_of(cards: &[CardPos], tile_w: f32) -> Vec<usize> {
    cards
        .iter()
        .map(|c| (c.x / (tile_w + GRID_GAP)).round() as usize)
        .collect()
}

fn gallery_metrics(spring_value: f32, spring_target: f32) -> GridMetrics {
    let sb = layout_sidebar_width(false, spring_value, spring_target);
    gallery_grid_metrics(WINDOW_W, sb, 0.0, 0, TILE_SCALE)
}

fn layout_columns(metrics: GridMetrics) -> Vec<usize> {
    let layout = waterfall_cards(&aspects(), metrics.cols, metrics.tile_w, TOP_SAFE_H, GRID_GAP);
    columns_of(&layout.cards, metrics.tile_w)
}

fn layout_sig(metrics: GridMetrics) -> (usize, u32) {
    (metrics.cols, (metrics.avail_w * 2.0) as u32)
}

// 考卷 1（同列数缩放零跳列）：同一 5 列下，侧栏从展开到收起全部中间宽度与两端，
// 全部 9 张卡片的列索引必须完全一致。
#[::core::prelude::v1::test]
fn same_column_count_width_sweep_has_zero_column_jumps() {
    let open = gallery_metrics(SIDEBAR_W, SIDEBAR_W);
    let closed = gallery_metrics(0.0, 0.0);
    assert_eq!(open.cols, 5);
    assert_eq!(closed.cols, 5);
    let baseline = layout_columns(open);

    let mut switched = 0usize;
    for step in 0..=28 {
        let sb = SIDEBAR_W * step as f32 / 28.0;
        let metrics = gallery_metrics(sb, sb);
        assert_eq!(metrics.cols, 5, "临界窗宽下中间宽度 {sb:.1} 应保持 5 列");
        let got = layout_columns(metrics);
        if got != baseline {
            switched += got
                .iter()
                .zip(&baseline)
                .filter(|(a, b)| a != b)
                .count();
            assert_eq!(
                got, baseline,
                "sb={sb:.1} 同列数缩放下不得有卡片跨列跳动（累计 {switched} 张）"
            );
        }
    }
    assert_eq!(layout_columns(closed), baseline, "侧栏展开/收起两端列索引必须一致");
    assert_eq!(layout_columns(open)[TALL_IX], layout_columns(closed)[TALL_IX]);
}

struct Transition {
    rebuilds: usize,
    tall_columns: Vec<usize>,
}

fn run_transition(
    spring: &mut crate::motion::Spring,
    collapsed: bool,
    last_sig: &mut Option<(usize, u32)>,
) -> Transition {
    spring.set(if collapsed { 0.0 } else { SIDEBAR_W });
    let mut rebuilds = 0usize;
    let mut tall_columns = Vec::new();
    loop {
        let active = spring.step(1.0 / 60.0);
        let metrics = gallery_metrics(spring.value, spring.target);
        let sig = layout_sig(metrics);
        if Some(sig) != *last_sig {
            *last_sig = Some(sig);
            rebuilds += 1;
        }
        tall_columns.push(layout_columns(metrics)[TALL_IX]);
        if !active {
            break;
        }
    }
    Transition {
        rebuilds,
        tall_columns,
    }
}

// 考卷 2（收起/展开侧栏过渡帧零来回跳动）：在临界窗宽模拟一次完整收起再展开的逐帧
// 弹簧序列，每次切换布局重排不超过 1 次（直接落目标态），长图列号不出现 a→b→a 横跳。
#[::core::prelude::v1::test]
fn sidebar_toggle_transition_rebuilds_once_and_never_jumps_back_and_forth() {
    let mut spring = crate::motion::Spring::new(SIDEBAR_W);
    let mut last_sig = Some(layout_sig(gallery_metrics(spring.value, spring.target)));
    let mut sequence = vec![layout_columns(gallery_metrics(spring.value, spring.target))[TALL_IX]];

    let collapse = run_transition(&mut spring, true, &mut last_sig);
    assert!(
        collapse.rebuilds <= 1,
        "收起侧栏过渡应一次落目标态，实际重排 {} 次",
        collapse.rebuilds
    );
    sequence.extend(collapse.tall_columns);

    let expand = run_transition(&mut spring, false, &mut last_sig);
    assert!(
        expand.rebuilds <= 1,
        "展开侧栏过渡应一次落目标态，实际重排 {} 次",
        expand.rebuilds
    );
    sequence.extend(expand.tall_columns);

    let mut compressed: Vec<usize> = Vec::new();
    for col in sequence {
        if compressed.last() != Some(&col) {
            compressed.push(col);
        }
    }
    for window in compressed.windows(3) {
        assert_ne!(
            window[0], window[2],
            "过渡帧长图列号发生 a→b→a 来回横跳: {compressed:?}"
        );
    }
    assert_eq!(compressed.len(), 1, "同列数下收起/展开全程长图列号应恒定: {compressed:?}");
}
