//! 本机外部来源登记只读发现：Obsidian / Logseq 文件版 / 思源。
//!
//! 单独成文件避免 `desktop_ops.rs` 继续膨胀；只读本机登记与必要目录元数据。

use super::*;

impl Worker {
    /// 执行观察 Obsidian 类库或 Logseq/思源登记候选发现任务并回传消息。
    pub(super) fn run_external_registry_ops(&mut self, job: Job) {
        match job {
            Job::ObsidianLoadVaults => {
                let vaults = fullfold_core::external_source::discover_vaults();
                let _ = self.tx.send(Msg::ObsidianVaults(vaults));
            }
            Job::ExternalPresetDiscover(preset) => {
                let result = fullfold_core::external_registry::discover_preset_candidates(preset);
                let _ = self.tx.send(Msg::ExternalPresetCandidates { preset, result });
            }
            _ => {}
        }
    }
}
