//! 剪贴板图片识别提示的 devtools 状态快照（真窗口验证用）。

use crate::state::clipboard_prompt::ClipboardPromptPhase;

pub(super) fn prompt_json(app: &crate::AppView) -> serde_json::Value {
    let Some(prompt) = app.clipboard_prompt.prompt.as_ref() else {
        return serde_json::Value::Null;
    };
    let (phase, error) = match &prompt.phase {
        ClipboardPromptPhase::Ready => ("ready", None),
        ClipboardPromptPhase::Importing => ("importing", None),
        ClipboardPromptPhase::Failed(reason) => ("failed", Some(reason.clone())),
    };
    serde_json::json!({
        "phase": phase,
        "error": error,
        "width": prompt.width,
        "height": prompt.height,
        "bytes": prompt.byte_len,
        "fingerprint": prompt.fingerprint,
    })
}

pub(super) fn remembered_json(app: &crate::AppView) -> Option<String> {
    app.clipboard_prompt.remembered_fingerprint.clone()
}
