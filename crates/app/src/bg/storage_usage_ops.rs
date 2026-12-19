//! Read-only storage usage snapshots for settings (run on the background worker).

use super::*;

impl Worker {
    pub(super) fn cache_usage_snapshot(&self) -> std::result::Result<CacheUsage, String> {
        match &self.backend {
            Some(b) => b.cache_usage().map_err(super::err),
            None => Err(crate::i18n::t("尚未打开储存库").to_string()),
        }
    }

    pub(super) fn storage_usage_snapshot(
        &self,
    ) -> std::result::Result<fullfold_core::storage_usage::StorageUsage, String> {
        let cache = self.cache_usage_snapshot()?;
        let Some(b) = &self.backend else {
            return Err(crate::i18n::t("尚未打开储存库").to_string());
        };
        let info = b.info();
        Ok(fullfold_core::storage_usage::scan_library(&info.root, &cache))
    }
}
