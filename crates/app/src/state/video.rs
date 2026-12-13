//! Video download and engine state owned by the main window.

use crate::{VideoDlUi, VideoEngineInstallUi, api::ItemId, bg};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct VideoState {
    pub downloads: HashMap<ItemId, VideoDlUi>,
    pub failures: HashMap<ItemId, String>,
    pub engines: Option<std::result::Result<bg::VideoEnginesReport, String>>,
    pub install: Option<VideoEngineInstallUi>,
}

impl VideoState {
    /// Video jobs and engine installation previously survived library switches.
    pub(crate) fn reset_for_library(&mut self) {}
}
