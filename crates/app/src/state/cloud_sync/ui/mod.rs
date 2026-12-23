//! 云同步设置页 UI 子状态（纯逻辑，不触碰网络/磁盘，不做 GPUI 渲染）。
//!
//! 所有表单草稿（含密钥/令牌/配对码）只留在内存与草稿结构内，绝不持久化；
//! `Debug` 输出对密钥类字段与配对码/令牌永远脱敏。页面跳转、返回栈、测试结果失效、
//! 部署进度/暂停、配对码倒计时与二次确认按键裁决都在子模块以纯函数/纯状态实现，便于单测。

mod deploy;
mod form;
mod state;

pub use deploy::*;
pub use form::*;
pub use state::*;

/// 地址格式提示（与原型逐字一致）。
pub const ADDRESS_FORMAT_ERROR: &str = "请填写完整的服务器地址，例如 https://sync.example.com";
/// 连接测试成功文案（与原型逐字一致）。
pub const TEST_OK_TEXT: &str = "连接成功，可以读取和写入。";
/// 连接测试进行中文案。
pub const TEST_BUSY_TEXT: &str = "正在检查连接和读写权限…";
/// 配对进行中文案。
pub const PAIR_BUSY_TEXT: &str = "正在配对并连接…";

/// 云同步设置页场景（对应原型 0/1/2/3/4/7/8 及设备配对弹层）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CloudSyncScene {
    /// 初始接入（三选一）。
    Start,
    /// 连接 S3 存储表单。
    S3Form,
    /// 连接 WebDAV 表单。
    WebDavForm,
    /// 部署到自己的 Cloudflare 向导。
    DeployWizard,
    /// 用密钥连接已有自部署服务器。
    SelfHostedKeyForm,
    /// 使用一次性配对码连接已有自部署服务器。
    SelfHostedPairForm,
    /// 设备与配对码弹层（底层仍渲染运行态）。
    DevicesPairing,
    /// 运行态（当前存储 / 我的图库 / 记录）。
    Running,
}

impl CloudSyncScene {
    /// 页头标题（与原型逐字一致）。
    pub fn page_title(self) -> &'static str {
        match self {
            Self::Start | Self::Running | Self::DevicesPairing => "云同步",
            Self::S3Form => "连接 S3 存储",
            Self::WebDavForm => "连接 WebDAV",
            Self::DeployWizard => "部署到自己的 Cloudflare",
            Self::SelfHostedKeyForm => "用密钥连接",
            Self::SelfHostedPairForm => "使用配对码",
        }
    }

    /// 是否为表单/向导场景（有输入草稿）。
    pub fn is_form(self) -> bool {
        matches!(
            self,
            Self::S3Form
                | Self::WebDavForm
                | Self::DeployWizard
                | Self::SelfHostedKeyForm
                | Self::SelfHostedPairForm
        )
    }

    /// 表单场景对应的草稿槽（非表单返回 None）。
    pub fn form_slot(self) -> Option<CloudSyncScene> {
        self.is_form().then_some(self)
    }
}

/// 场景对应的介绍文案（表单/向导）。
pub fn form_intro(scene: CloudSyncScene) -> &'static str {
    match scene {
        CloudSyncScene::S3Form => {
            "在存储服务的控制台找到存储桶地址，再创建一组有读写权限的密钥。"
        }
        CloudSyncScene::WebDavForm => {
            "填写服务商提供的 WebDAV 地址，选择一个专门用于同步的目录。"
        }
        CloudSyncScene::SelfHostedKeyForm => "从已连接电脑的「设备与配对码」复制连接密钥。",
        CloudSyncScene::SelfHostedPairForm => {
            "在已连接电脑上打开「设备与配对码」，生成一次性配对码。"
        }
        CloudSyncScene::DeployWizard => {
            "用自己的免费 Cloudflare 账号部署，约需 19 秒。默认 4 GiB，无需绑卡。"
        }
        _ => "",
    }
}

/// 场景对应的安全提示文案（含换行段落）。
pub fn form_notes(scene: CloudSyncScene) -> &'static [&'static str] {
    match scene {
        CloudSyncScene::S3Form => &["密钥只保存在本机钥匙串。连接成功后，本机的改动会自动同步。"],
        CloudSyncScene::WebDavForm => &[
            "坚果云请使用单独生成的应用密码，不要填登录密码。",
            "密码只保存在本机钥匙串。首次连接后，改动会自动同步。",
        ],
        CloudSyncScene::SelfHostedKeyForm => {
            &["密钥只保存在本机钥匙串。连接成功后，本机的改动会自动同步。"]
        }
        CloudSyncScene::SelfHostedPairForm => &["配对码 10 分钟内有效，只能使用一次。"],
        CloudSyncScene::DeployWizard => {
            &["令牌仅用于这次部署，完成后会清除。连接密钥保存在本机钥匙串。请勿将令牌或密钥发给他人。"]
        }
        _ => &[],
    }
}

/// 初始接入页介绍文案。
pub fn start_intro(connected: bool) -> &'static str {
    if connected {
        "新存储连接成功后才会切换，原存储里的内容会保留。"
    } else {
        "选择自己的存储，让多台电脑上的剪藏和批注保持同步。"
    }
}

/// 校验服务器地址格式（http/https + 非空主机 + 无空白）。
pub fn validate_server_address(raw: &str) -> Result<(), &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(ADDRESS_FORMAT_ERROR);
    }
    let Some(scheme_end) = trimmed.find("://") else {
        return Err(ADDRESS_FORMAT_ERROR);
    };
    let scheme = &trimmed[..scheme_end];
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err(ADDRESS_FORMAT_ERROR);
    }
    let rest = &trimmed[scheme_end + 3..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err(ADDRESS_FORMAT_ERROR);
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../../tests/unit/cloud_sync_ui_tests.rs"]
mod tests;
