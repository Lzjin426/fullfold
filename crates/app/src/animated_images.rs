//! 动图有界解码与帧缓存：GIF / 动态 WebP / APNG（动效 AVIF 探测后安全回退首帧）。
//!
//! 红线：禁止把动图原件直接交给 GPUI `img(path)`（会一次性解码全部帧）。这里在
//! 专用后台线程里逐帧解码、缩放到有界尺寸、先扣减全局像素预算再交给界面；界面只
//! 用单帧 `RenderImage` 渲染，不经过 GPUI 的多帧自动播放路径。
//!
//! 预算：
//! - 全局解码帧字节预算（在途 + 显示 + 帧缓存共用）：[`ANIM_PIXEL_BUDGET_BYTES`]；
//! - 帧缓存软预算：[`ANIM_CACHE_BUDGET_BYTES`] + 条目上限；
//! - 单帧最大边 [`ANIM_FRAME_MAX_EDGE`]、源文件大小/尺寸/帧数上限；超限或解码
//!   失败一律返回 `Fallback`，由界面回退静态首帧。

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui_kit::*;
use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder, Frame, ImageDecoder, RgbaImage};

pub(crate) use crate::media_sniff::AnimatedKind as AnimatedFormat;

/// 解码后帧的最长边：统一缩到 ≤1024，帧字节上限 4 MiB。
pub(crate) const ANIM_FRAME_MAX_EDGE: u32 = 1024;
/// 单帧解码后 RGBA 字节硬上限。
pub(crate) const ANIM_FRAME_MAX_BYTES: usize = 8 * 1024 * 1024;
/// 单个动图源文件大小上限；超过直接回退静态首帧。
pub(crate) const ANIM_SOURCE_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// 源图最长边上限。
pub(crate) const ANIM_SOURCE_MAX_EDGE: u32 = 4096;
/// 源图像素总量上限，避免超大画布一次性展开。
pub(crate) const ANIM_SOURCE_MAX_PIXELS: u64 = 12_000_000;
/// 单轮动画最多帧数，极端长图集回退静态首帧。
pub(crate) const ANIM_MAX_FRAMES: usize = 2000;
/// 全局解码像素硬预算（在途帧 + 当前显示帧 + 帧缓存）。
pub(crate) const ANIM_PIXEL_BUDGET_BYTES: usize = 48 * 1024 * 1024;
/// 帧缓存软预算。
pub(crate) const ANIM_CACHE_BUDGET_BYTES: usize = 24 * 1024 * 1024;
/// 帧缓存条目上限。
pub(crate) const ANIM_CACHE_ENTRY_CAP: usize = 12;
/// 同时活跃的动图解码线程上限（仅可见区域会申请）。
pub(crate) const ANIM_MAX_ACTIVE_PLAYERS: usize = 6;
/// 帧间隔下限 / 上限与 0 延迟兜底（毫秒），防止异常文件把界面拖入忙循环。
const ANIM_DELAY_MIN_MS: u32 = 20;
const ANIM_DELAY_MAX_MS: u32 = 1000;
const ANIM_DELAY_DEFAULT_MS: u32 = 100;
/// 探测缓存条目上限。
const PROBE_CACHE_CAP: usize = 512;

/// 文件指纹：路径 + 长度 + mtime 变化后旧缓存自然失效。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FileStamp {
    pub len: u64,
    pub modified_ns: u128,
}

impl FileStamp {
    pub(crate) fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let modified_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        Some(Self {
            len: meta.len(),
            modified_ns,
        })
    }
}

/// 帧缓存键。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FrameKey {
    pub path: PathBuf,
    pub stamp: FileStamp,
    pub index: usize,
}

impl FrameKey {
    pub(crate) fn new(path: PathBuf, stamp: FileStamp, index: usize) -> Self {
        Self {
            path,
            stamp,
            index,
        }
    }
}

/// 全局像素预算占用凭证：Drop 时归还字节数。
pub(crate) struct BudgetLease {
    limiter: AnimationLimiter,
    bytes: usize,
}

impl Drop for BudgetLease {
    fn drop(&mut self) {
        let inner = &self.limiter.inner;
        let _ = inner
            .used_bytes
            .fetch_update(Ordering::AcqRel, Ordering::Relaxed, |cur| {
                Some(cur.saturating_sub(self.bytes))
            });
    }
}

/// 活跃解码线程凭证。
pub(crate) struct PlayerGuard {
    limiter: AnimationLimiter,
}

impl Drop for PlayerGuard {
    fn drop(&mut self) {
        let _ = self
            .limiter
            .inner
            .active_players
            .fetch_update(Ordering::AcqRel, Ordering::Relaxed, |cur| {
                Some(cur.saturating_sub(1))
            });
    }
}

/// 跨线程共享的动图资源限制器（预算 + 活跃线程数）。
#[derive(Clone)]
pub(crate) struct AnimationLimiter {
    inner: Arc<LimiterInner>,
    budget: usize,
    max_players: usize,
}

struct LimiterInner {
    used_bytes: AtomicUsize,
    active_players: AtomicUsize,
}

impl AnimationLimiter {
    pub(crate) fn new(budget: usize, max_players: usize) -> Self {
        Self {
            inner: Arc::new(LimiterInner {
                used_bytes: AtomicUsize::new(0),
                active_players: AtomicUsize::new(0),
            }),
            budget,
            max_players: max_players.max(1),
        }
    }

    pub(crate) fn default_limits() -> Self {
        Self::new(ANIM_PIXEL_BUDGET_BYTES, ANIM_MAX_ACTIVE_PLAYERS)
    }

    pub(crate) fn used_bytes(&self) -> usize {
        self.inner.used_bytes.load(Ordering::Acquire)
    }

    /// 预留解码后帧字节；超出全局硬预算返回 `None`。
    pub(crate) fn try_reserve(&self, bytes: usize) -> Option<BudgetLease> {
        if bytes == 0 || bytes > self.budget {
            return None;
        }
        let mut cur = self.inner.used_bytes.load(Ordering::Acquire);
        loop {
            let next = cur.checked_add(bytes)?;
            if next > self.budget {
                return None;
            }
            match self.inner.used_bytes.compare_exchange_weak(
                cur,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(BudgetLease {
                        limiter: self.clone(),
                        bytes,
                    });
                }
                Err(actual) => cur = actual,
            }
        }
    }

    /// 申请一个活跃解码线程名额。
    pub(crate) fn try_acquire_player(&self) -> Option<PlayerGuard> {
        let mut cur = self.inner.active_players.load(Ordering::Acquire);
        loop {
            if cur >= self.max_players {
                return None;
            }
            match self.inner.active_players.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(PlayerGuard {
                        limiter: self.clone(),
                    });
                }
                Err(actual) => cur = actual,
            }
        }
    }
}

/// 一帧已缩放的动图帧：单帧 `RenderImage`，持有一份预算凭证。
pub(crate) struct AnimatedFrame {
    pub(crate) image: Arc<RenderImage>,
    pub(crate) delay_ms: u32,
    pub(crate) bytes: usize,
    _lease: BudgetLease,
}

/// 单帧构建失败：Input 表示源尺寸/单帧超限（永久），Budget 表示全局预算暂满（可重试）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FrameBuildError {
    Invalid,
    Budget,
}

impl AnimatedFrame {
    fn new(
        mut buffer: RgbaImage,
        delay_ms: u32,
        limiter: &AnimationLimiter,
    ) -> Result<Self, FrameBuildError> {
        let (w, h) = (buffer.width(), buffer.height());
        if w == 0 || h == 0 || w.max(h) > ANIM_FRAME_MAX_EDGE {
            return Err(FrameBuildError::Invalid);
        }
        let bytes = (w as usize)
            .checked_mul(h as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(FrameBuildError::Invalid)?;
        if bytes == 0 || bytes > ANIM_FRAME_MAX_BYTES {
            return Err(FrameBuildError::Invalid);
        }
        let lease = limiter.try_reserve(bytes).ok_or(FrameBuildError::Budget)?;
        // GPUI RenderImage 约定 BGRA；图像解码器输出 RGBA，这里做一次 R/B 通道交换。
        for px in buffer.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        // 单帧 RenderImage：GPUI 不会把它当成多帧动图自动续播。
        let buffer = std::mem::replace(&mut buffer, RgbaImage::new(1, 1));
        let render = RenderImage::new(vec![Frame::new(buffer)]);
        Ok(Self {
            image: Arc::new(render),
            delay_ms,
            bytes,
            _lease: lease,
        })
    }
}

/// AnimatedFrame 最后一个引用释放时入队的 GPU 纹理解绑队列。
static PENDING_IMAGE_DROPS: OnceLock<Mutex<Vec<Arc<RenderImage>>>> = OnceLock::new();

fn pending_image_drops() -> &'static Mutex<Vec<Arc<RenderImage>>> {
    PENDING_IMAGE_DROPS.get_or_init(|| Mutex::new(Vec::new()))
}

impl Drop for AnimatedFrame {
    fn drop(&mut self) {
        // 不在任意线程直接触碰 GPUI；交由主线程下一帧统一 drop_image，保证共享帧最后释放必回收。
        if let Ok(mut queue) = pending_image_drops().lock() {
            queue.push(self.image.clone());
        }
    }
}

/// 主线程释放已无 AnimatedFrame 引用的动图帧纹理；每次渲染 / 槽位渲染时调用。
pub(crate) fn drain_pending_image_drops(cx: &mut App, mut window: Option<&mut Window>) {
    let pending: Vec<Arc<RenderImage>> = match pending_image_drops().lock() {
        Ok(mut queue) => std::mem::take(&mut *queue),
        Err(_) => return,
    };
    for image in pending {
        cx.drop_image(image, window.as_deref_mut());
    }
}

#[cfg(test)]
pub(crate) fn pending_image_drops_len() -> usize {
    pending_image_drops().lock().map(|q| q.len()).unwrap_or(0)
}

#[cfg(test)]
pub(crate) fn clear_pending_image_drops() {
    if let Ok(mut queue) = pending_image_drops().lock() {
        queue.clear();
    }
}

/// 有界帧缓存：按加入顺序 LRU 淘汰，条目上限与字节预算双约束。
pub(crate) struct FrameCache {
    entries: HashMap<FrameKey, Arc<AnimatedFrame>>,
    order: VecDeque<FrameKey>,
    bytes: usize,
    budget: usize,
    entry_cap: usize,
}

impl FrameCache {
    pub(crate) fn new(budget: usize, entry_cap: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
            budget,
            entry_cap: entry_cap.max(1),
        }
    }

    pub(crate) fn default_limits() -> Self {
        Self::new(ANIM_CACHE_BUDGET_BYTES, ANIM_CACHE_ENTRY_CAP)
    }

    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn get(&mut self, key: &FrameKey) -> Option<Arc<AnimatedFrame>> {
        let frame = self.entries.get(key).cloned()?;
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
        Some(frame)
    }

    /// 插入一帧，返回被淘汰的帧（调用方在主线程 `drop_image` 释放图集纹理）。
    pub(crate) fn insert(&mut self, key: FrameKey, frame: Arc<AnimatedFrame>) -> Vec<Arc<AnimatedFrame>> {
        let mut evicted = Vec::new();
        if self.entries.contains_key(&key) {
            self.remove_into(&key, &mut evicted);
        }
        if frame.bytes > self.budget {
            return evicted;
        }
        self.bytes = self.bytes.saturating_add(frame.bytes);
        self.entries.insert(key.clone(), frame);
        self.order.push_back(key);
        while self.bytes > self.budget || self.entries.len() > self.entry_cap {
            let Some(oldest) = self.order.front().cloned() else {
                break;
            };
            self.remove_into(&oldest, &mut evicted);
        }
        evicted
    }

    fn remove_into(&mut self, key: &FrameKey, evicted: &mut Vec<Arc<AnimatedFrame>>) {
        if let Some(frame) = self.entries.remove(key) {
            self.bytes = self.bytes.saturating_sub(frame.bytes);
            evicted.push(frame);
        }
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
    }
}

/// GPUI 全局动图运行时：帧缓存 + 预算限制器。
pub(crate) struct AnimatedRuntime {
    pub(crate) limiter: AnimationLimiter,
    pub(crate) cache: FrameCache,
}

impl Default for AnimatedRuntime {
    fn default() -> Self {
        Self {
            limiter: AnimationLimiter::default_limits(),
            cache: FrameCache::default_limits(),
        }
    }
}

impl Global for AnimatedRuntime {}

pub(crate) fn runtime(cx: &mut App) -> &mut AnimatedRuntime {
    cx.default_global::<AnimatedRuntime>()
}

/// 缓存探针结果：文件指纹 + 动画三态。
#[derive(Clone, Copy, Debug)]
pub(crate) struct CachedAnimationProbe {
    pub(crate) stamp: FileStamp,
    pub(crate) state: crate::media_sniff::AnimationState,
}

struct ProbeCache {
    entries: HashMap<PathBuf, CachedAnimationProbe>,
    order: VecDeque<PathBuf>,
}

static PROBE_CACHE: OnceLock<Mutex<ProbeCache>> = OnceLock::new();

fn probe_cache() -> &'static Mutex<ProbeCache> {
    PROBE_CACHE.get_or_init(|| {
        Mutex::new(ProbeCache {
            entries: HashMap::new(),
            order: VecDeque::new(),
        })
    })
}

/// 缓存嗅探：元数据指纹（长度 + mtime）未变才命中内存结果；同路径文件被覆盖后自动重嗅探。
pub(crate) fn cached_animated_probe(path: &Path) -> Option<CachedAnimationProbe> {
    let stamp = FileStamp::of(path)?;
    if let Ok(cache) = probe_cache().lock()
        && let Some(hit) = cache.entries.get(path)
        && hit.stamp == stamp
    {
        return Some(*hit);
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let state = crate::media_sniff::animation_state_file(path, &ext);
    let probe = CachedAnimationProbe { stamp, state };
    if let Ok(mut cache) = probe_cache().lock() {
        if cache.entries.contains_key(path) {
            cache.entries.insert(path.to_path_buf(), probe);
            return Some(probe);
        }
        if cache.entries.len() >= PROBE_CACHE_CAP
            && let Some(old) = cache.order.pop_front()
        {
            cache.entries.remove(&old);
        }
        cache.entries.insert(path.to_path_buf(), probe);
        cache.order.push_back(path.to_path_buf());
    }
    Some(probe)
}

/// 显式让路径探针失效（文章/预览重新打开或文件可能被替换时调用）。
pub(crate) fn invalidate_animated_probe(path: &Path) {
    if let Ok(mut cache) = probe_cache().lock() {
        cache.entries.remove(path);
        if let Some(pos) = cache.order.iter().position(|p| p == path) {
            cache.order.remove(pos);
        }
    }
}

pub(crate) fn before_animated_probe_refresh(path: &Path) {
    invalidate_animated_probe(path);
}

/// 当前路径是否可经增量解码器流式播放（GIF / 动效 WebP / APNG）。
pub(crate) fn is_decodable_animated_path(path: &Path) -> bool {
    cached_animated_probe(path).is_some_and(|probe| {
        matches!(probe.state, crate::media_sniff::AnimationState::Animated(kind) if kind.is_decodable())
    })
}

/// 保持兼容旧调用名：仅对可增量解码的真动图返回 true。
pub(crate) fn is_animated_path_cached(cx: &mut App, path: &Path) -> bool {
    let _ = cx;
    is_decodable_animated_path(path)
}

/// 不能交给 GPUI `img(原件)` 的情况：确认为非解码动图（AVIF）或无法判定动静。
pub(crate) fn needs_static_fallback(path: &Path) -> bool {
    match cached_animated_probe(path).map(|probe| probe.state) {
        Some(crate::media_sniff::AnimationState::Animated(kind)) => !kind.is_decodable(),
        Some(crate::media_sniff::AnimationState::Static) => false,
        Some(crate::media_sniff::AnimationState::Unknown) | None => true,
    }
}

/// 路径是否可安全地直连 GPUI 静态图源（确认静态或无动画风险）。
pub(crate) fn is_safe_static_original(path: &Path) -> bool {
    matches!(
        cached_animated_probe(path).map(|probe| probe.state),
        Some(crate::media_sniff::AnimationState::Static)
    )
}

/// 动图格式嗅探：只在确认为动图时返回格式；Unknown/静态返回 None。
pub(crate) fn probe_animated_format(path: &Path) -> Option<AnimatedFormat> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match crate::media_sniff::animation_state_file(path, &ext) {
        crate::media_sniff::AnimationState::Animated(kind) => Some(kind),
        _ => None,
    }
}

/// GIF/WebP/APNG 的 0 延迟与异常延迟归一。
pub(crate) fn normalize_delay_ms(ms: u32) -> u32 {
    if ms == 0 {
        ANIM_DELAY_DEFAULT_MS
    } else {
        ms.clamp(ANIM_DELAY_MIN_MS, ANIM_DELAY_MAX_MS)
    }
}

fn check_source_dims(dims: (u32, u32)) -> bool {
    let (w, h) = dims;
    if w == 0 || h == 0 || w.max(h) > ANIM_SOURCE_MAX_EDGE {
        return false;
    }
    (w as u64).saturating_mul(h as u64) <= ANIM_SOURCE_MAX_PIXELS
}

fn scale_frame(buffer: RgbaImage) -> RgbaImage {
    let (w, h) = (buffer.width(), buffer.height());
    let edge = w.max(h);
    if edge <= ANIM_FRAME_MAX_EDGE {
        return buffer;
    }
    let scale = ANIM_FRAME_MAX_EDGE as f32 / edge as f32;
    let nw = ((w as f32) * scale).round().max(1.0) as u32;
    let nh = ((h as f32) * scale).round().max(1.0) as u32;
    image::imageops::resize(&buffer, nw, nh, image::imageops::FilterType::Triangle)
}

fn open_frames(
    path: &Path,
    format: AnimatedFormat,
) -> Option<Box<dyn Iterator<Item = image::ImageResult<Frame>>>> {
    let file = std::fs::File::open(path).ok()?;
    let reader = std::io::BufReader::new(file);
    match format {
        AnimatedFormat::Gif => {
            let decoder = GifDecoder::new(reader).ok()?;
            if !check_source_dims(decoder.dimensions()) {
                return None;
            }
            Some(Box::new(decoder.into_frames()))
        }
        AnimatedFormat::WebP => {
            let mut decoder = WebPDecoder::new(reader).ok()?;
            if !decoder.has_animation() || !check_source_dims(decoder.dimensions()) {
                return None;
            }
            let _ = decoder.set_background_color(image::Rgba([0, 0, 0, 0]));
            Some(Box::new(decoder.into_frames()))
        }
        AnimatedFormat::Apng => {
            let decoder = PngDecoder::new(reader).ok()?;
            if !decoder.is_apng().ok()? || !check_source_dims(decoder.dimensions()) {
                return None;
            }
            let animation = decoder.apng().ok()?;
            Some(Box::new(animation.into_frames()))
        }
        AnimatedFormat::Avif => None,
    }
}

/// 交给界面的消息。
pub(crate) enum ProducerMsg {
    Frame(Arc<AnimatedFrame>, usize),
    /// 名额或全局预算暂满：允许稍后重试，不永久置失败。
    Deferred,
    /// 不可解码 / 损坏 / 超大 / 非法单帧：冻结已在播的帧或回退静态首帧。
    Fallback,
}

/// 在专用后台线程按顺序逐帧解码并推入有界通道；接收端丢弃后线程自然退出。
pub(crate) fn spawn_producer(
    source: PathBuf,
    tx: async_channel::Sender<ProducerMsg>,
    limiter: AnimationLimiter,
) {
    let _ = std::thread::Builder::new()
        .name("ff-anim-decode".to_string())
        .spawn(move || run_producer(source, tx, limiter));
}

fn send_message(tx: &async_channel::Sender<ProducerMsg>, msg: ProducerMsg) -> bool {
    #[cfg(not(target_family = "wasm"))]
    {
        tx.send_blocking(msg).is_ok()
    }
    #[cfg(target_family = "wasm")]
    {
        let _ = (tx, msg);
        false
    }
}

fn run_producer(
    source: PathBuf,
    tx: async_channel::Sender<ProducerMsg>,
    limiter: AnimationLimiter,
) {
    let send_fallback = |tx: &async_channel::Sender<ProducerMsg>| {
        let _ = send_message(tx, ProducerMsg::Fallback);
    };
    let send_deferred = |tx: &async_channel::Sender<ProducerMsg>| {
        let _ = send_message(tx, ProducerMsg::Deferred);
    };
    let Some(_guard) = limiter.try_acquire_player() else {
        send_deferred(&tx);
        return;
    };
    let Ok(meta) = std::fs::metadata(&source) else {
        send_fallback(&tx);
        return;
    };
    if meta.len() == 0 || meta.len() > ANIM_SOURCE_MAX_BYTES {
        send_fallback(&tx);
        return;
    }
    let Some(format) = probe_animated_format(&source) else {
        send_fallback(&tx);
        return;
    };
    if !format.is_decodable() {
        send_fallback(&tx);
        return;
    }
    let mut first_pass = true;
    loop {
        let Some(mut frames) = open_frames(&source, format) else {
            send_fallback(&tx);
            return;
        };
        let mut budget_exhausted = false;
        let mut index = 0usize;
        loop {
            let Some(next) = frames.next() else {
                break;
            };
            let frame = match next {
                Ok(frame) => frame,
                Err(_) => {
                    send_fallback(&tx);
                    return;
                }
            };
            let delay_ms = normalize_delay_ms(
                u32::try_from(Duration::from(frame.delay()).as_millis()).unwrap_or(u32::MAX),
            );
            let scaled = scale_frame(frame.into_buffer());
            let anim = match AnimatedFrame::new(scaled, delay_ms, &limiter) {
                Ok(anim) => anim,
                Err(FrameBuildError::Budget) => {
                    // 全局预算暂满：交回重试，不永久置失败。
                    send_deferred(&tx);
                    return;
                }
                Err(FrameBuildError::Invalid) => {
                    budget_exhausted = true;
                    break;
                }
            };
            if !send_message(&tx, ProducerMsg::Frame(std::sync::Arc::new(anim), index)) {
                return;
            }
            index += 1;
            if index > ANIM_MAX_FRAMES {
                budget_exhausted = true;
                break;
            }
        }
        if budget_exhausted {
            send_fallback(&tx);
            return;
        }
        if index == 0 || (first_pass && index <= 1) {
            // 空动画 / 静态单帧：交回静态首帧语义。
            send_fallback(&tx);
            return;
        }
        first_pass = false;
        // 让出一点时间片再开始下一轮循环解码，避免空转占满单核。
        std::thread::yield_now();
    }
}

#[cfg(test)]
#[path = "../tests/unit/animated_images_tests.rs"]
mod tests;
