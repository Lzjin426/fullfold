//! 云同步连接表单字段定义、校验与内存草稿（密钥/令牌仅内存，Debug 脱敏）。

use std::fmt;

use super::super::config::{CloudConnectionConfig, CloudSecret};
use super::{CloudSyncScene, PAIR_BUSY_TEXT, TEST_BUSY_TEXT, TEST_OK_TEXT};

/// 表单字段描述（标签、占位、是否密钥、是否可选）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloudFieldSpec {
    /// 字段标签。
    pub label: &'static str,
    /// 输入占位文案。
    pub placeholder: &'static str,
    /// 是否密钥类（掩码 + 显示切换 + Debug 脱敏）。
    pub secret: bool,
    /// 是否可选（留空也可提交）。
    pub optional: bool,
}

const fn field(label: &'static str, placeholder: &'static str, secret: bool) -> CloudFieldSpec {
    CloudFieldSpec {
        label,
        placeholder,
        secret,
        optional: false,
    }
}

const fn optional_field(
    label: &'static str,
    placeholder: &'static str,
    secret: bool,
) -> CloudFieldSpec {
    CloudFieldSpec {
        label,
        placeholder,
        secret,
        optional: true,
    }
}

const S3_FIELDS: [CloudFieldSpec; 6] = [
    field("Endpoint", "https://s3.example.com", false),
    field("Bucket", "fullfold", false),
    optional_field("区域（可选）", "auto", false),
    optional_field("路径前缀（可选）", "clips/", false),
    field("Access Key ID", "请输入 Access Key ID", false),
    field("Secret Key", "请输入 Secret Key", true),
];
const WEBDAV_FIELDS: [CloudFieldSpec; 4] = [
    field("WebDAV 地址", "https://dav.jianguoyun.com/dav/", false),
    optional_field("同步目录", "/Fullfold", false),
    field("账号", "alice@example.com", false),
    field("应用密码", "请输入应用密码", true),
];
const SELFHOSTED_KEY_FIELDS: [CloudFieldSpec; 2] = [
    field("服务器地址", "https://sync.example.com", false),
    field("连接密钥", "请输入连接密钥", true),
];
const SELFHOSTED_PAIR_FIELDS: [CloudFieldSpec; 2] = [
    field("服务器地址", "https://sync.example.com", false),
    field("一次性配对码", "请输入一次性配对码", true),
];
const DEPLOY_FIELDS: [CloudFieldSpec; 1] = [field("API 令牌", "请输入 API 令牌", true)];
const NO_FIELDS: [CloudFieldSpec; 0] = [];

/// 场景对应的字段顺序（严格按原型）。
pub fn field_specs(scene: CloudSyncScene) -> &'static [CloudFieldSpec] {
    match scene {
        CloudSyncScene::S3Form => &S3_FIELDS,
        CloudSyncScene::WebDavForm => &WEBDAV_FIELDS,
        CloudSyncScene::SelfHostedKeyForm => &SELFHOSTED_KEY_FIELDS,
        CloudSyncScene::SelfHostedPairForm => &SELFHOSTED_PAIR_FIELDS,
        CloudSyncScene::DeployWizard => &DEPLOY_FIELDS,
        _ => &NO_FIELDS,
    }
}

/// 字段分组拆点：前 `split` 个归「存储位置」，其余归「访问凭据」（0 → 「连接信息」）。
pub fn field_split(scene: CloudSyncScene) -> usize {
    match scene {
        CloudSyncScene::S3Form => 4,
        CloudSyncScene::WebDavForm => 2,
        _ => 0,
    }
}

/// 密钥字段索引（每张表单仅最后一个字段为密钥类）。
pub fn secret_field_index(scene: CloudSyncScene) -> Option<usize> {
    let specs = field_specs(scene);
    specs.iter().position(|spec| spec.secret)
}

/// 表单测试阶段。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormTestPhase {
    /// 未测试或字段改动后测试失效。
    Idle,
    /// 正在测试（或配对中）。
    Testing,
    /// 测试成功且字段未再变化。
    Passed,
    /// 测试失败人话文案。
    Failed(String),
}

/// 表单结果行反馈。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormFeedbackKind {
    /// 进行中。
    Busy,
    /// 成功。
    Ok,
    /// 失败。
    Fail,
}

/// 表单结果行展示数据。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormFeedback {
    /// 展示文案。
    pub text: String,
    /// 反馈语义。
    pub kind: FormFeedbackKind,
}

/// 单张连接表单的内存草稿。
#[derive(Clone, PartialEq, Eq)]
pub struct CloudSyncFormDraft {
    pub(super) scene: CloudSyncScene,
    fields: Vec<String>,
    secret_visible: bool,
    test_phase: FormTestPhase,
    tested_fingerprint: Option<u64>,
}

impl CloudSyncFormDraft {
    /// 构造空草稿（WebDAV 同步目录默认 `/Fullfold`）。
    pub fn new(scene: CloudSyncScene) -> Self {
        let specs = field_specs(scene);
        let mut fields = vec![String::new(); specs.len()];
        if scene == CloudSyncScene::WebDavForm && !fields.is_empty() {
            fields[1] = "/Fullfold".to_string();
        }
        Self {
            scene,
            fields,
            secret_visible: false,
            test_phase: FormTestPhase::Idle,
            tested_fingerprint: None,
        }
    }

    /// 从已有连接回填（仅保留地址/目录等非密字段，密钥留空要求重填）。
    pub fn for_repair(connection: &CloudConnectionConfig) -> Option<Self> {
        match connection {
            CloudConnectionConfig::S3 {
                endpoint,
                bucket,
                region,
                prefix,
                ..
            } => {
                let mut draft = Self::new(CloudSyncScene::S3Form);
                draft.fields[0] = endpoint.clone();
                draft.fields[1] = bucket.clone();
                draft.fields[2] = region.clone();
                draft.fields[3] = prefix.clone();
                Some(draft)
            }
            CloudConnectionConfig::WebDav { url, directory, .. } => {
                let mut draft = Self::new(CloudSyncScene::WebDavForm);
                draft.fields[0] = url.clone();
                draft.fields[1] = directory.clone();
                Some(draft)
            }
            CloudConnectionConfig::SelfHosted { endpoint, .. } => {
                let mut draft = Self::new(CloudSyncScene::SelfHostedKeyForm);
                draft.fields[0] = endpoint.clone();
                Some(draft)
            }
        }
    }

    /// 所属场景。
    pub fn scene(&self) -> CloudSyncScene {
        self.scene
    }

    /// 字段数量。
    pub fn len(&self) -> usize {
        self.fields.len()
    }

    /// 是否没有任何字段（非表单）。
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// 读取字段原值。
    pub fn field(&self, index: usize) -> &str {
        self.fields.get(index).map(String::as_str).unwrap_or("")
    }

    /// 全部字段（只读）。
    pub fn fields(&self) -> &[String] {
        &self.fields
    }

    /// 密钥是否明文显示。
    pub fn secret_visible(&self) -> bool {
        self.secret_visible
    }

    /// 切换密钥明文显示。
    pub fn toggle_secret(&mut self) {
        self.secret_visible = !self.secret_visible;
    }

    /// 设置密钥显示状态（输入框同步用）。
    pub fn set_secret_visible(&mut self, visible: bool) {
        self.secret_visible = visible;
    }

    /// 修改字段；值变化会使已通过的测试失效并清空反馈。
    pub fn set_field(&mut self, index: usize, value: &str) -> bool {
        let Some(slot) = self.fields.get_mut(index) else {
            return false;
        };
        if slot == value {
            return false;
        }
        *slot = value.to_string();
        if self.test_phase != FormTestPhase::Idle {
            self.test_phase = FormTestPhase::Idle;
        }
        self.tested_fingerprint = None;
        true
    }

    /// 必填项是否齐全（S3 区域/前缀可选；WebDAV 目录为空时按默认 `/Fullfold`）。
    pub fn complete(&self) -> bool {
        let specs = field_specs(self.scene);
        specs.iter().enumerate().all(|(index, spec)| {
            if spec.optional {
                return true;
            }
            let value = self.field(index);
            if spec.secret {
                !value.trim().is_empty()
            } else {
                !value.trim().is_empty()
            }
        })
    }

    /// 字段指纹（任一字段变化即变化）。
    pub fn fingerprint(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |bytes: &[u8]| {
            for byte in bytes {
                hash ^= *byte as u64;
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            hash ^= 0xff;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        };
        mix(self.scene.page_title().as_bytes());
        for value in &self.fields {
            mix(&(value.len() as u64).to_le_bytes());
            mix(value.as_bytes());
        }
        hash
    }

    /// 当前测试结果是否仍对应当前字段。
    pub fn tested_ok(&self) -> bool {
        matches!(self.test_phase, FormTestPhase::Passed)
            && self.tested_fingerprint == Some(self.fingerprint())
    }

    /// 测试阶段（只读）。
    pub fn test_phase(&self) -> &FormTestPhase {
        &self.test_phase
    }

    /// 是否正在测试/配对中。
    pub fn is_testing(&self) -> bool {
        matches!(self.test_phase, FormTestPhase::Testing)
    }

    /// 是否可以发起连接测试。
    pub fn can_test(&self) -> bool {
        self.scene != CloudSyncScene::SelfHostedPairForm
            && self.scene != CloudSyncScene::DeployWizard
            && self.complete()
            && !self.is_testing()
    }

    /// 是否可以保存并开始同步（测试通过后；配对场景无需测试）。
    pub fn can_save(&self) -> bool {
        if !self.complete() || self.is_testing() {
            return false;
        }
        match self.scene {
            CloudSyncScene::SelfHostedPairForm => true,
            CloudSyncScene::DeployWizard => false,
            _ => self.tested_ok(),
        }
    }

    /// 开始连接测试：清空旧结果并进入 Testing。
    pub fn begin_test(&mut self) -> bool {
        if !self.can_test() {
            return false;
        }
        self.test_phase = FormTestPhase::Testing;
        self.tested_fingerprint = None;
        true
    }

    /// 开始配对（配对中禁用重复提交；字段改动会回到 Idle）。
    pub fn begin_pair(&mut self) -> bool {
        if self.scene != CloudSyncScene::SelfHostedPairForm
            || !self.complete()
            || self.is_testing()
        {
            return false;
        }
        self.test_phase = FormTestPhase::Testing;
        self.tested_fingerprint = None;
        true
    }

    /// 应用连接测试结果；仅当仍在 Testing 时生效。
    pub fn apply_test_result(&mut self, result: &Result<String, String>) {
        if !self.is_testing() {
            return;
        }
        match result {
            Ok(_) => {
                if self.complete() {
                    self.test_phase = FormTestPhase::Passed;
                    self.tested_fingerprint = Some(self.fingerprint());
                } else {
                    self.test_phase = FormTestPhase::Idle;
                    self.tested_fingerprint = None;
                }
            }
            Err(message) => {
                self.test_phase = FormTestPhase::Failed(message.clone());
                self.tested_fingerprint = None;
            }
        }
    }

    /// 直接标记失败（地址格式提示、保存失败、配对失败等）。
    pub fn fail(&mut self, message: impl Into<String>) {
        self.test_phase = FormTestPhase::Failed(message.into());
        self.tested_fingerprint = None;
    }

    /// 结果行反馈数据。
    pub fn feedback(&self) -> Option<FormFeedback> {
        match &self.test_phase {
            FormTestPhase::Idle => None,
            FormTestPhase::Testing => Some(FormFeedback {
                text: if self.scene == CloudSyncScene::SelfHostedPairForm {
                    PAIR_BUSY_TEXT.to_string()
                } else {
                    TEST_BUSY_TEXT.to_string()
                },
                kind: FormFeedbackKind::Busy,
            }),
            FormTestPhase::Passed if self.tested_ok() => Some(FormFeedback {
                text: TEST_OK_TEXT.to_string(),
                kind: FormFeedbackKind::Ok,
            }),
            FormTestPhase::Passed => None,
            FormTestPhase::Failed(message) => Some(FormFeedback {
                text: message.clone(),
                kind: FormFeedbackKind::Fail,
            }),
        }
    }

    /// 组装连接配置与密钥（仅 S3 / WebDAV / 自部署密钥表单）。
    pub fn build_connection(&self) -> Option<(CloudConnectionConfig, CloudSecret)> {
        match self.scene {
            CloudSyncScene::S3Form => Some((
                CloudConnectionConfig::new_s3(
                    "S3",
                    self.field(0).trim(),
                    self.field(1).trim(),
                    self.field(2).trim(),
                    self.field(3).trim(),
                ),
                CloudSecret::s3(self.field(4).trim(), self.field(5)),
            )),
            CloudSyncScene::WebDavForm => Some((
                CloudConnectionConfig::new_webdav(
                    "WebDAV",
                    self.field(0).trim(),
                    self.field(1).trim(),
                ),
                CloudSecret::webdav(self.field(2).trim(), self.field(3)),
            )),
            CloudSyncScene::SelfHostedKeyForm => Some((
                CloudConnectionConfig::new_self_hosted("自部署", self.field(0).trim()),
                CloudSecret::self_hosted(self.field(1).trim()),
            )),
            _ => None,
        }
    }

    /// 配对表单的服务器地址与一次性配对码。
    pub fn pair_inputs(&self) -> Option<(String, String)> {
        (self.scene == CloudSyncScene::SelfHostedPairForm).then(|| {
            (
                self.field(0).trim().to_string(),
                self.field(1).trim().to_string(),
            )
        })
    }

    /// 当前场景的首个地址字段（S3/WebDAV/自部署/配对均在第 0 位）。
    pub fn address(&self) -> &str {
        self.field(0)
    }
}

impl fmt::Debug for CloudSyncFormDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let specs = field_specs(self.scene);
        let mut out = f.debug_struct("CloudSyncFormDraft");
        out.field("scene", &self.scene);
        for (index, value) in self.fields.iter().enumerate() {
            let secret = specs.get(index).is_some_and(|spec| spec.secret);
            if secret {
                out.field(&format!("field{index}"), &"<redacted>");
            } else {
                out.field(&format!("field{index}"), value);
            }
        }
        out.field("secret_visible", &self.secret_visible)
            .field("test_phase", &self.test_phase)
            .field("tested_fingerprint", &self.tested_fingerprint)
            .finish()
    }
}
