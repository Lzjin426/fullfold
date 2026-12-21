// Fullfold 意见反馈 Worker 常量（与客户端 crates/app/src/feedback 保持一致）。
// 密钥、仓库名、R2 公共子域全部走 Cloudflare 环境变量/Secret，绝不写入仓库。

export const MAX_DESCRIPTION_CHARS = 8000;
export const MAX_SCREENSHOTS = 3;
export const MAX_SCREENSHOT_BYTES = 5 * 1024 * 1024;
export const MAX_DIAGNOSTICS_BYTES = 64 * 1024;
// 3 张 5 MiB 截图 + 表单字段与 multipart 边界余量。
export const MAX_REQUEST_BYTES = 16 * 1024 * 1024;

export const KIND_VALUES = ["bug", "suggestion", "other"] as const;
export const KIND_LABELS: Record<string, string> = {
  bug: "问题反馈",
  suggestion: "功能建议",
  other: "其他",
};

export const STATUS_LABELS = ["已收到", "排查中", "已修复", "暂不计划"] as const;
export const DEFAULT_STATUS_LABEL = STATUS_LABELS[0];

// 只有带「回复：」前缀的 Issue 评论会同步到客户端的「我的反馈」。
export const REPLY_PREFIXES = ["回复：", "回复:"] as const;

export const GITHUB_API_BASE = "https://api.github.com";
export const GITHUB_API_VERSION = "2022-11-28";
export const WORKER_USER_AGENT = "Fullfold-Feedback-Worker";

// Worker 生成并回给 App 的截图 key（随机 UUID + 规范扩展名）。
export const IMAGE_KEY_RE =
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\.(png|jpg|webp|gif)$/;

export const TRACKING_TOKEN_HEADER = "X-Feedback-Token";

export const IMAGE_MARKER_START = "<!-- fullfold:images:start -->";
export const IMAGE_MARKER_END = "<!-- fullfold:images:end -->";

// 基础限流（每个 Worker isolate 内存滑动窗口；Cloudflare 边缘可用内置限流作兜底）。
export const SUBMIT_RATE_LIMIT = { limit: 5, windowSeconds: 10 * 60 } as const;
export const READ_RATE_LIMIT = { limit: 120, windowSeconds: 60 } as const;
