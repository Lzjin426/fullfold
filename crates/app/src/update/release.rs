//! Release versions, asset selection, and metadata parsing.

// ---------- 版本号 ----------

/// 语义化版本号：多段数字 + SemVer 预发布标识。
///
/// 缺失的 major/minor/patch 按 0 补齐（`v0.2` 等价于 `v0.2.0`），但核心段必须是纯数字；
/// 预发布按 SemVer 规则比较（数字标识按数值、字母标识按字典序，数字低于字母），
/// `0.2.0-alpha.1 < 0.2.0-rc.1 < 0.2.0-rc.2 < 0.2.0`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub nums: Vec<u64>,
    pub prerelease: Vec<String>,
}

impl Version {
    /// 严格解析 `v0.2.0` / `1.10.3-beta.1+build` 等写法；非法段一律拒绝。
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
        // 先拆 build metadata（校验后丢弃）与预发布段。
        let (core_and_pre, build) = match s.split_once('+') {
            Some((a, b)) => (a, Some(b)),
            None => (s, None),
        };
        if let Some(build) = build {
            if build.is_empty()
                || !build.split('.').all(|part| {
                    !part.is_empty()
                        && part
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-')
                })
            {
                return None;
            }
        }
        let (core, pre) = match core_and_pre.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (core_and_pre, None),
        };
        if core.is_empty() {
            return None;
        }
        let mut nums = Vec::new();
        for part in core.split('.') {
            // 必须是纯数字段：`1abc`、`3foo`、空段都拒绝。
            if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            nums.push(part.parse::<u64>().ok()?);
        }
        while nums.len() < 3 {
            nums.push(0);
        }
        let mut prerelease = Vec::new();
        if let Some(pre) = pre {
            if pre.is_empty() {
                return None;
            }
            for id in pre.split('.') {
                if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                    return None;
                }
                // 数字标识不允许前导零（SemVer）。
                if id.len() > 1
                    && id.starts_with('0')
                    && id.chars().all(|c| c.is_ascii_digit())
                {
                    return None;
                }
                prerelease.push(id.to_string());
            }
        }
        Some(Version { nums, prerelease })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        let len = self.nums.len().max(other.nums.len());
        for i in 0..len {
            let a = self.nums.get(i).copied().unwrap_or(0);
            let b = other.nums.get(i).copied().unwrap_or(0);
            match a.cmp(&b) {
                Ordering::Equal => {}
                other => return other,
            }
        }
        match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                for (a, b) in self.prerelease.iter().zip(other.prerelease.iter()) {
                    let ord = compare_prerelease_id(a, b);
                    if ord != Ordering::Equal {
                        return ord;
                    }
                }
                self.prerelease.len().cmp(&other.prerelease.len())
            }
        }
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease_id(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let a_num = a.chars().all(|c| c.is_ascii_digit());
    let b_num = b.chars().all(|c| c.is_ascii_digit());
    match (a_num, b_num) {
        (true, true) => a
            .parse::<u64>()
            .unwrap_or(u64::MAX)
            .cmp(&b.parse::<u64>().unwrap_or(u64::MAX)),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => a.cmp(b),
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let core = self
            .nums
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(".");
        write!(f, "{core}")?;
        if !self.prerelease.is_empty() {
            write!(f, "-{}", self.prerelease.join("."))?;
        }
        Ok(())
    }
}

/// 去掉标签前缀 `v`，用于界面展示。
pub fn display_version(tag: &str) -> String {
    let t = tag.trim();
    t.strip_prefix(['v', 'V']).unwrap_or(t).to_string()
}

// ---------- 平台资产 ----------

/// 需要匹配的安装包类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    MacosArm64,
    MacosX86_64,
    WindowsX64,
    LinuxX86_64,
}

impl Target {
    /// 当前编译目标对应的安装包类型；不支持的平台返回 `None`。
    pub fn current() -> Option<Self> {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            Some(Target::MacosArm64)
        }
        #[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
        {
            Some(Target::MacosX86_64)
        }
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        {
            Some(Target::WindowsX64)
        }
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            Some(Target::LinuxX86_64)
        }
        #[cfg(not(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "macos", not(target_arch = "aarch64")),
            all(target_os = "windows", target_arch = "x86_64"),
            all(target_os = "linux", target_arch = "x86_64"),
        )))]
        {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Target::MacosArm64 => "macOS Apple Silicon",
            Target::MacosX86_64 => "macOS Intel",
            Target::WindowsX64 => "Windows x64",
            Target::LinuxX86_64 => "Linux x86_64",
        }
    }

    /// 资产名是否属于该平台的安装包（`Fullfold-v0.2.0-macos-arm64.dmg` 等）。
    pub fn matches(self, name: &str) -> bool {
        let n = name.to_ascii_lowercase();
        match self {
            Target::MacosArm64 => {
                n.ends_with(".dmg") && (n.contains("macos-arm64") || n.contains("mac-arm64"))
            }
            Target::MacosX86_64 => {
                n.ends_with(".dmg")
                    && (n.contains("macos-x86_64")
                        || n.contains("macos-x64")
                        || n.contains("macos-intel"))
            }
            Target::WindowsX64 => {
                let is_setup_exe =
                    n.ends_with(".exe") && (n.contains("setup") || n.contains("installer"));
                (is_setup_exe || n.ends_with(".zip"))
                    && n.contains("windows")
                    && (n.contains("x64") || n.contains("x86_64"))
            }
            Target::LinuxX86_64 => {
                (n.ends_with(".tar.gz") || n.ends_with(".tgz"))
                    && n.contains("linux")
                    && (n.contains("x86_64") || n.contains("x64"))
            }
        }
    }

    /// 从一组 Release 资产中挑选最适合当前平台的安装包。
    ///
    /// Windows x64 同时发布一键安装向导（`.exe`）与绿色便携包（`.zip`）时，优先选 `.exe` 安装向导；
    /// 旧版本仅提供 `.zip` 时自动回退到 `.zip`，保证平滑升级。
    pub fn select_asset<'a>(self, assets: &'a [Asset]) -> Option<&'a Asset> {
        if matches!(self, Target::WindowsX64) {
            if let Some(installer) = assets.iter().find(|a| {
                self.matches(&a.name) && a.name.to_ascii_lowercase().ends_with(".exe")
            }) {
                return Some(installer);
            }
        }
        assets.iter().find(|a| self.matches(&a.name))
    }
}

// ---------- Release 解析 ----------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub notes: Option<String>,
    pub page_url: Option<String>,
    pub assets: Vec<Asset>,
}

/// 解析 GitHub `releases/latest` JSON（只取更新需要的字段）。
pub fn parse_release(json: &str) -> Result<Release, String> {
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|e| crate::i18n::tf("更新信息解析失败：{e}", &[("e", format!("{}", e))]))?;
    let tag = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| crate::i18n::t("更新信息缺少 tag_name").to_string())?
        .to_string();
    let notes = v
        .get("body")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    let page_url = v
        .get("html_url")
        .and_then(|x| x.as_str())
        .map(str::to_string);
    let mut assets = Vec::new();
    if let Some(list) = v.get("assets").and_then(|x| x.as_array()) {
        for a in list {
            let Some(name) = a.get("name").and_then(|x| x.as_str()) else {
                continue;
            };
            let Some(url) = a.get("browser_download_url").and_then(|x| x.as_str()) else {
                continue;
            };
            assets.push(Asset {
                name: name.to_string(),
                url: url.to_string(),
                size: a.get("size").and_then(|x| x.as_u64()),
            });
        }
    }
    Ok(Release {
        tag,
        notes,
        page_url,
        assets,
    })
}
