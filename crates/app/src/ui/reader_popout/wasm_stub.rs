//! 网页演示（wasm）空桩：独立阅读窗仅桌面端提供，保持跨端同签名编译。

use super::logic::*;
use crate::AppView;
use gpui_kit::*;

impl AppView {
    pub(crate) fn prune_reader_popouts(&mut self, _cx: &App) {}
    pub(crate) fn open_reader_popout(
        &mut self,
        _id: &str,
        _anchor: Option<(f32, f32)>,
        _cx: &mut Context<Self>,
    ) {
    }
    pub(crate) fn close_all_reader_popouts(&mut self, _cx: &mut Context<Self>) {}
    pub(crate) fn broadcast_reader_event(
        &mut self,
        _event: ReaderSyncEvent,
        _skip_key: Option<&str>,
        _cx: &mut Context<Self>,
    ) {
    }
    pub(crate) fn apply_reader_sync_event(
        &mut self,
        _event: ReaderSyncEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }
    pub(crate) fn emit_reader_event_from_popout(
        &mut self,
        _event: ReaderSyncEvent,
        _cx: &mut Context<Self>,
    ) {
    }
    pub(crate) fn locate_clip_in_main(
        &mut self,
        _id: &str,
        _prefer_snapshot: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }
    pub(crate) fn reader_popout_keys(&self) -> Vec<String> {
        Vec::new()
    }
    pub(crate) fn close_popout_menu(&mut self, _cx: &mut Context<Self>) {}
    pub(crate) fn toggle_popout_menu(&mut self, _cx: &mut Context<Self>) {}
    pub(crate) fn toggle_popout_pin(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}
    pub(crate) fn close_reader_popout(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}
    pub(crate) fn release_reader_popout_key(
        &mut self,
        _key: &str,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }
    pub(crate) fn broadcast_reader_translation_sync(
        &mut self,
        _clip_id: &str,
        _cx: &mut Context<Self>,
    ) {
    }
    pub(crate) fn flush_pending_reader_sync(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }
}
