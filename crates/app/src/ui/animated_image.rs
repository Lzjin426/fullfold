//! 有界动图视图组件：只消费 `animated_images` 解码出的单帧 RenderImage。
//!
//! - 只对经缓存嗅探确认为可增量解码的本地动图启用；静态图、AVIF 与远程图走原静态路径；
//! - 仅当前景且视口可见、窗口激活时保留生产者；离屏/遮挡立即关闭通道释放线程与名额；
//! - 名额/预算暂满时回退首帧并按退避重试；无缓存首帧时回退静态首帧，绝不 `img(原件)`。

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;
use std::time::Duration;

use gpui_kit::*;

use crate::animated_images::{
    AnimatedFrame, AnimatedRuntime, AnimationLimiter, FileStamp, FrameKey, ProducerMsg,
    spawn_producer,
};

/// 名额/预算暂满时的重试间隔。
const RETRY_DELAY_MS: u64 = 250;

/// 背景阅读器/图集动图是否允许播放：灯箱、模态或 QuickLook 打开时关闭，避免争抢名额与预算。
static BACKGROUND_PLAYBACK_ALLOWED: AtomicBool = AtomicBool::new(true);

pub(crate) fn set_background_playback_allowed(allowed: bool) {
    BACKGROUND_PLAYBACK_ALLOWED.store(allowed, Ordering::Release);
}

fn background_playback_allowed() -> bool {
    BACKGROUND_PLAYBACK_ALLOWED.load(Ordering::Acquire)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotFit {
    Fill,
    Contain,
    Cover,
    ScaleDown,
    None,
}

impl SlotFit {
    fn from_object_fit(fit: ObjectFit) -> Self {
        match fit {
            ObjectFit::Fill => Self::Fill,
            ObjectFit::Contain => Self::Contain,
            ObjectFit::Cover => Self::Cover,
            ObjectFit::ScaleDown => Self::ScaleDown,
            ObjectFit::None => Self::None,
        }
    }

    fn tag(self) -> u8 {
        match self {
            Self::Fill => 0,
            Self::Contain => 1,
            Self::Cover => 2,
            Self::ScaleDown => 3,
            Self::None => 4,
        }
    }

    fn to_object_fit(self) -> ObjectFit {
        match self {
            Self::Fill => ObjectFit::Fill,
            Self::Contain => ObjectFit::Contain,
            Self::Cover => ObjectFit::Cover,
            Self::ScaleDown => ObjectFit::ScaleDown,
            Self::None => ObjectFit::None,
        }
    }
}

pub(crate) struct AnimatedImageSlot {
    source: PathBuf,
    stamp: FileStamp,
    fallback: Option<PathBuf>,
    fit: SlotFit,
    radius: f32,
    foreground: bool,
    current: Option<Arc<AnimatedFrame>>,
    permanent_failure: bool,
    visible: Arc<AtomicBool>,
    wake_tx: async_channel::Sender<()>,
}

impl AnimatedImageSlot {
    #[allow(clippy::too_many_arguments)]
    fn new(
        source: PathBuf,
        stamp: FileStamp,
        fallback: Option<PathBuf>,
        fit: ObjectFit,
        radius: f32,
        foreground: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let limiter = crate::animated_images::runtime(cx).limiter.clone();
        let first_key = FrameKey::new(source.clone(), stamp, 0);
        let current = crate::animated_images::runtime(cx).cache.get(&first_key);
        let visible = Arc::new(AtomicBool::new(false));
        let (wake_tx, wake_rx) = async_channel::bounded::<()>(1);
        spawn_pump(source.clone(), limiter, wake_rx, cx);
        Self {
            source,
            stamp,
            fallback,
            fit: SlotFit::from_object_fit(fit),
            radius,
            foreground,
            current,
            permanent_failure: false,
            visible,
            wake_tx,
        }
    }
}

enum PumpEvent {
    Frame(Result<ProducerMsg, async_channel::RecvError>),
    Wake,
}

async fn next_pump_event(
    frames: &async_channel::Receiver<ProducerMsg>,
    wake: &async_channel::Receiver<()>,
) -> PumpEvent {
    let mut frame = pin!(frames.recv());
    let mut woke = pin!(wake.recv());
    std::future::poll_fn(|cx| {
        if let Poll::Ready(value) = frame.as_mut().poll(cx) {
            return Poll::Ready(PumpEvent::Frame(value));
        }
        if let Poll::Ready(value) = woke.as_mut().poll(cx) {
            let _ = value;
            return Poll::Ready(PumpEvent::Wake);
        }
        Poll::Pending
    })
    .await
}

/// 等待帧间隔/重试退避，或被可见性变化唤醒（返回 true）。
async fn wait_timer_or_wake<F: Future>(timer: F, wake: &async_channel::Receiver<()>) -> bool {
    let mut timer = pin!(timer);
    let mut woke = pin!(wake.recv());
    std::future::poll_fn(|cx| {
        if let Poll::Ready(_) = woke.as_mut().poll(cx) {
            return Poll::Ready(true);
        }
        if let Poll::Ready(_) = timer.as_mut().poll(cx) {
            return Poll::Ready(false);
        }
        Poll::Pending
    })
    .await
}

fn spawn_pump(
    source: PathBuf,
    limiter: AnimationLimiter,
    wake_rx: async_channel::Receiver<()>,
    cx: &mut Context<AnimatedImageSlot>,
) {
    let bg = cx.background_executor().clone();
    cx.spawn(async move |this, cx| {
        loop {
            // 不可见阶段不创建生产者线程、不启动轮询定时器，只等可见性变化唤醒。
            loop {
                let Some((visible, failed)) = this
                    .update(cx, |slot, _| {
                        (
                            slot.visible.load(Ordering::Acquire),
                            slot.permanent_failure,
                        )
                    })
                    .ok()
                else {
                    return;
                };
                if failed {
                    return;
                }
                if visible {
                    break;
                }
                if wake_rx.recv().await.is_err() {
                    return;
                }
            }

            let (tx, rx) = async_channel::bounded::<ProducerMsg>(1);
            spawn_producer(source.clone(), tx.clone(), limiter.clone());

            'playing: loop {
                let Some((visible, failed)) = this
                    .update(cx, |slot, _| {
                        (
                            slot.visible.load(Ordering::Acquire),
                            slot.permanent_failure,
                        )
                    })
                    .ok()
                else {
                    drop(rx);
                    drop(tx);
                    return;
                };
                if failed {
                    drop(rx);
                    drop(tx);
                    return;
                }
                if !visible {
                    // 关闭通道让生产者从阻塞发送/解码中立即退出并归还 PlayerGuard 与预算租约。
                    drop(rx);
                    drop(tx);
                    break 'playing;
                }

                match next_pump_event(&rx, &wake_rx).await {
                    PumpEvent::Wake => continue 'playing,
                    PumpEvent::Frame(Ok(ProducerMsg::Frame(frame, index))) => {
                        let delay_ms = frame.delay_ms;
                        let alive = this
                            .update(cx, |slot, cx| {
                                slot.current = Some(frame.clone());
                                let key = FrameKey::new(slot.source.clone(), slot.stamp, index);
                                let evicted = {
                                    let rt = cx.default_global::<AnimatedRuntime>();
                                    rt.cache.insert(key, frame)
                                };
                                // 被淘汰帧的最后一个 Arc 释放时由 Drop 队列统一回收纹理。
                                drop(evicted);
                                cx.notify();
                            })
                            .is_ok();
                        if !alive {
                            drop(rx);
                            drop(tx);
                            return;
                        }
                        let delay = Duration::from_millis(u64::from(delay_ms));
                        if wait_timer_or_wake(bg.timer(delay), &wake_rx).await {
                            continue 'playing;
                        }
                    }
                    PumpEvent::Frame(Ok(ProducerMsg::Fallback)) => {
                        let _ = this.update(cx, |slot, cx| {
                            // 永久失败：保留已播帧或静态首帧，不再重试。
                            slot.permanent_failure = true;
                            cx.notify();
                        });
                        drop(rx);
                        drop(tx);
                        return;
                    }
                    PumpEvent::Frame(Ok(ProducerMsg::Deferred)) | PumpEvent::Frame(Err(_)) => {
                        drop(rx);
                        drop(tx);
                        let delay = Duration::from_millis(RETRY_DELAY_MS);
                        let _ = wait_timer_or_wake(bg.timer(delay), &wake_rx).await;
                        break 'playing;
                    }
                }
            }
        }
    })
    .detach();
}

impl Render for AnimatedImageSlot {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        crate::animated_images::drain_pending_image_drops(_cx, Some(window));
        let content: AnyElement = if let Some(frame) = &self.current {
            img(frame.image.clone())
                .size_full()
                .object_fit(self.fit.to_object_fit())
                .rounded(px(self.radius))
                .into_any_element()
        } else if let Some(fallback) = &self.fallback {
            crate::ui::widgets::asset_img(fallback)
                .size_full()
                .object_fit(self.fit.to_object_fit())
                .rounded(px(self.radius))
                .into_any_element()
        } else {
            div().size_full().into_any_element()
        };
        let visible = self.visible.clone();
        let wake = self.wake_tx.clone();
        let foreground = self.foreground;
        let probe = canvas(
            move |bounds, window, _cx| {
                let vp = window.viewport_size();
                let intersects = bounds.origin.x < vp.width
                    && bounds.origin.x + bounds.size.width > px(0.)
                    && bounds.origin.y < vp.height
                    && bounds.origin.y + bounds.size.height > px(0.);
                // 前景（灯箱/详情/快看）不受背景遮挡门限制；背景内容在模态/灯箱覆盖时暂停释放。
                let allowed = foreground || background_playback_allowed();
                let next = intersects && window.is_window_active() && allowed;
                let prev = visible.swap(next, Ordering::AcqRel);
                if prev != next {
                    let _ = wake.try_send(());
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .size_full();
        div()
            .relative()
            .size_full()
            .child(content)
            .child(crate::ui::widgets::animated_corner_badge(8., 8.))
            .child(probe)
    }
}

#[allow(clippy::too_many_arguments)]
fn path_key_tag(
    tag: &str,
    path: &Path,
    stamp: FileStamp,
    fallback: Option<&Path>,
    fit: SlotFit,
    radius: f32,
    foreground: bool,
) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    tag.hash(&mut hasher);
    path.hash(&mut hasher);
    stamp.len.hash(&mut hasher);
    stamp.modified_ns.hash(&mut hasher);
    fallback.hash(&mut hasher);
    fit.tag().hash(&mut hasher);
    radius.to_bits().hash(&mut hasher);
    foreground.hash(&mut hasher);
    format!("anim:{tag}:{:016x}", hasher.finish())
}

/// 本地可解码动图原件 → 有界动图视图；静态图、AVIF、未知/缺失文件返回 `None` 走安全静态路径。
///
/// `fallback` 是静态首帧（缩略图/阅读器首帧缓存），用于首帧加载前与异常回退。
/// `foreground` 标记灯箱/详情/快看等前景槽位；背景槽位在模态/灯箱遮挡时暂停。
#[allow(clippy::too_many_arguments)]
pub(crate) fn animated_or_none(
    window: &mut Window,
    cx: &mut App,
    tag: &str,
    source: Option<PathBuf>,
    fallback: Option<PathBuf>,
    fit: ObjectFit,
    radius: f32,
    foreground: bool,
) -> Option<AnyElement> {
    let source = source?;
    let probe = crate::animated_images::cached_animated_probe(&source)?;
    let crate::media_sniff::AnimationState::Animated(kind) = probe.state else {
        return None;
    };
    if !kind.is_decodable() {
        return None;
    }
    let fit_enum = SlotFit::from_object_fit(fit);
    let key = path_key_tag(
        tag,
        &source,
        probe.stamp,
        fallback.as_deref(),
        fit_enum,
        radius,
        foreground,
    );
    let view = window.use_keyed_state(
        ElementId::Name(key.into()),
        cx,
        move |_window, cx| {
            AnimatedImageSlot::new(
                source,
                probe.stamp,
                fallback,
                fit_enum.to_object_fit(),
                radius,
                foreground,
                cx,
            )
        },
    );
    Some(div().relative().size_full().child(view).into_any_element())
}

/// 旧叠层/未知动画容器用的安全静态占位源：绝不把动图原件交给 GPUI `img`。
pub(crate) fn placeholder_image_source() -> ImageSource {
    static PLACEHOLDER: OnceLock<Arc<RenderImage>> = OnceLock::new();
    let image = PLACEHOLDER
        .get_or_init(|| {
            let buffer = image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 0]));
            Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))
        })
        .clone();
    ImageSource::from(image)
}
