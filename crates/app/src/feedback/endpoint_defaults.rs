// 反馈服务默认地址的单一真相源：由 `build.rs`（include!）与单元测试共用。

// 正式 release/dist 构建默认接入的公开反馈服务地址（不含密钥）。
pub(crate) const DEFAULT_RELEASE_ENDPOINT: &str = "https://feedback-api.fullfold.xyz";

// 解析编译期注入的 Worker 地址：非空环境变量始终优先；未设/空白时仅正式
// release/dist 构建启用默认地址，其余测试/开发构建保持未配置（空串）。
pub(crate) fn resolve_compiled_endpoint(
    explicit: Option<&str>,
    default_enabled: bool,
) -> String {
    let trimmed = explicit.map(str::trim).unwrap_or("");
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    if default_enabled {
        DEFAULT_RELEASE_ENDPOINT.to_string()
    } else {
        String::new()
    }
}
