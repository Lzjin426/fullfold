//! 更新包下载、断点续传与校验（从 `update.rs` 拆出，保持单文件体量红线）。

use super::*;

#[cfg(not(target_family = "wasm"))]
fn call_following(url: &str, agent: &ureq::Agent, accept_json: bool) -> Result<ureq::Response, String> {
    call_following_with_headers(url, agent, accept_json, &[])
}

#[cfg(not(target_family = "wasm"))]
fn call_following_with_headers(
    url: &str,
    agent: &ureq::Agent,
    accept_json: bool,
    headers: &[(&str, &str)],
) -> Result<ureq::Response, String> {
    call_following_ranged(url, agent, accept_json, None, headers)
}

/// 带 `Range` 请求头的手动重定向跟随（断点续传）。
#[cfg(not(target_family = "wasm"))]
fn call_following_ranged(
    url: &str,
    agent: &ureq::Agent,
    accept_json: bool,
    range_from: Option<u64>,
    extra_headers: &[(&str, &str)],
) -> Result<ureq::Response, String> {
    let mut current = url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        validate_url(&current)?;
        let mut req = agent.get(&current).set("User-Agent", USER_AGENT);
        if accept_json {
            req = req.set("Accept", "application/vnd.github+json");
        }
        for (name, value) in extra_headers {
            req = req.set(name, value);
        }
        if let Some(offset) = range_from {
            req = req.set("Range", &format!("bytes={offset}-"));
        }
        match req.call() {
            Ok(resp) => {
                // redirects(0) 时 3xx 是正常响应，需要手动校验并跟随。
                let status = resp.status();
                if (300..400).contains(&status) {
                    let location = resp
                        .header("Location")
                        .ok_or_else(|| crate::i18n::t("更新服务器重定向缺少 Location").to_string())?;
                    current = resolve_location(&current, location);
                    continue;
                }
                // 纵深防御：最终 URL 也必须是允许的协议。
                validate_url(resp.get_url())?;
                return Ok(resp);
            }
            Err(ureq::Error::Status(code, resp)) if (300..400).contains(&code) => {
                let location = resp
                    .header("Location")
                    .ok_or_else(|| crate::i18n::t("更新服务器重定向缺少 Location").to_string())?;
                current = resolve_location(&current, location);
                continue;
            }
            // Range 起点已越过文件末尾：分片其实已经完整，交给校验阶段裁决。
            Err(ureq::Error::Status(416, _)) if range_from.is_some() => {
                return Err(RANGE_ALREADY_COMPLETE.to_string());
            }
            Err(e) => return Err(friendly_network_error(&e.to_string())),
        }
    }
    Err(crate::i18n::t("更新服务器跳转次数过多，请稍后重试").to_string())
}

/// 续传遇到 416 时的内部标记（`download_inner` 据此跳过下载直接校验）。
const RANGE_ALREADY_COMPLETE: &str = "__fullfold_range_complete__";

/// 把裸英文网络错误翻译成用户看得懂的原因。
pub fn friendly_network_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("timeout") || lower.contains("timed out") {
        return crate::i18n::t("连接更新服务器超时，请检查网络后重试").to_string();
    }
    if lower.contains("dns") || lower.contains("resolve") {
        return crate::i18n::t("找不到更新服务器，请检查网络连接后重试").to_string();
    }
    if lower.contains("certificate") || lower.contains("tls") || lower.contains("ssl") {
        return crate::i18n::t("更新服务器的安全连接失败，请稍后重试").to_string();
    }
    if lower.contains("connection") || lower.contains("network") || lower.contains("disconnected") {
        return crate::i18n::t("网络连接中断，请检查网络后重试").to_string();
    }
    crate::i18n::t("暂时连不上更新服务器，请稍后重试").to_string()
}

/// 断点续传决策：已有 `.part` 与声明总大小的关系（纯函数，便于单测）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResumePlan {
    /// 没有可复用的分片，从头下载。
    Fresh,
    /// 从偏移续传。
    Resume(u64),
    /// 分片已完整：跳过下载直接核对。
    Complete,
}

/// 已有分片大小 + 声明总大小 → 续传决策。
/// 分片比声明的总大小还大说明是旧文件残留，必须重下。
pub fn resume_plan(existing: u64, total: Option<u64>) -> ResumePlan {
    match (existing, total) {
        (0, _) => ResumePlan::Fresh,
        (have, Some(total)) if have == total => ResumePlan::Complete,
        (have, Some(total)) if have > total => ResumePlan::Fresh,
        (have, _) => ResumePlan::Resume(have),
    }
}

/// 解析 `Location`：支持绝对地址与以 `/` 开头的站内路径。
#[cfg(not(target_family = "wasm"))]
fn resolve_location(base: &str, location: &str) -> String {
    let loc = location.trim();
    if loc.starts_with("https://") || loc.starts_with("http://") {
        return loc.to_string();
    }
    if loc.starts_with('/') {
        if let Some(idx) = base.find("://") {
            let rest = &base[idx + 3..];
            let end = rest
                .find('/')
                .map(|i| idx + 3 + i)
                .unwrap_or(base.len());
            return format!("{}{}", &base[..end], loc);
        }
    }
    loc.to_string()
}

#[cfg(not(target_family = "wasm"))]
fn http_get_text(url: &str) -> Result<String, String> {
    http_get_text_with_headers(url, &[])
}

#[cfg(not(target_family = "wasm"))]
fn http_get_text_with_headers(url: &str, headers: &[(&str, &str)]) -> Result<String, String> {
    let resp = call_following_with_headers(url, &api_agent(), true, headers)?;
    resp.into_string()
        .map_err(|_| crate::i18n::t("读取更新信息失败，请稍后重试").to_string())
}

#[cfg(not(target_family = "wasm"))]
fn fetch_release(
    url: &str,
    headers: &[(&str, &str)],
) -> Result<(Release, Version), String> {
    let body = http_get_text_with_headers(url, headers)?;
    let release = parse_release(&body)?;
    let Some(latest) = Version::parse(&release.tag) else {
        return Err(crate::i18n::t("更新服务器返回了无法识别的版本信息，请稍后重试").to_string());
    };
    Ok((release, latest))
}

#[cfg(not(target_family = "wasm"))]
fn offer_from_release(
    release: Release,
    latest: Version,
    current_version: &Version,
    target: Target,
) -> Result<Option<Offer>, String> {
    if latest <= *current_version {
        return Ok(None);
    }
    let asset = target
        .select_asset(&release.assets)
        .cloned()
        .ok_or_else(|| crate::i18n::t("这个新版本暂时没有提供当前系统的安装包，请稍后重试").to_string())?;
    // 下载前就拒绝带路径的资产名，避免后续落盘阶段才暴露问题。
    validate_asset_name(&asset.name)?;
    validate_url(&asset.url)?;
    let sums = release
        .assets
        .iter()
        .find(|a| a.name == SHA256SUMS)
        .ok_or_else(|| crate::i18n::t("更新信息不完整（缺少校验文件），请稍后重试").to_string())?;
    validate_url(&sums.url)?;
    Ok(Some(Offer {
        version: latest.to_string(),
        tag: release.tag.clone(),
        asset,
        sums_url: sums.url.clone(),
        notes: release.notes,
        page_url: release.page_url,
    }))
}

/// 中转请求附带的最小环境头：只有版本、系统与架构，不含 install_id 或任何隐私。
pub fn relay_headers(current: &str, target: Target) -> Vec<(&'static str, String)> {
    let os = match target {
        Target::MacosArm64 | Target::MacosX86_64 => "macos",
        Target::WindowsX64 => "windows",
        Target::LinuxX86_64 => "linux",
    };
    let arch = match target {
        Target::MacosArm64 => "aarch64",
        Target::MacosX86_64 | Target::WindowsX64 | Target::LinuxX86_64 => "x86_64",
    };
    vec![
        ("X-Fullfold-Version", current.to_string()),
        ("X-Fullfold-OS", os.to_string()),
        ("X-Fullfold-Arch", arch.to_string()),
    ]
}

/// 优先请求自有域名中转；请求失败、超时、非 2xx 或返回非法 JSON 时自动静默回退
/// 直连 GitHub Releases API，确保更新检查没有单点风险。
#[cfg(not(target_family = "wasm"))]
pub fn check_with_fallback(
    primary: &str,
    fallback: &str,
    current: &str,
    target: Target,
) -> Result<Option<Offer>, String> {
    let current_version =
        Version::parse(current).ok_or_else(|| crate::i18n::tf("当前版本号无法解析：{current}", &[("current", format!("{}", current))]))?;
    let headers = relay_headers(current, target);
    let header_refs: Vec<(&str, &str)> = headers
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    let (release, latest) = match fetch_release(primary, &header_refs) {
        Ok(found) => found,
        Err(_) => fetch_release(fallback, &[])?,
    };
    offer_from_release(release, latest, &current_version, target)
}

/// 检查最新版本；无更新返回 `Ok(None)`，网络/解析问题返回 `Err`（调用方决定是否静默）。
#[cfg(not(target_family = "wasm"))]
pub fn check(api: &str, current: &str, target: Target) -> Result<Option<Offer>, String> {
    let current_version =
        Version::parse(current).ok_or_else(|| crate::i18n::tf("当前版本号无法解析：{current}", &[("current", format!("{}", current))]))?;
    let (release, latest) = fetch_release(api, &[])?;
    offer_from_release(release, latest, &current_version, target)
}

// ---------- 下载与校验 ----------

/// 从 `SHA256SUMS.txt` 中取出指定文件的校验和（支持 `hash  name` 与 `hash *name`）。
/// 单列/格式不符的行直接跳过，不影响后面的有效行。
pub fn find_sha256(sums: &str, name: &str) -> Option<String> {
    for line in sums.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.split_whitespace();
        let Some(hash) = it.next() else { continue };
        let Some(file) = it.next() else { continue };
        let file = file.trim_start_matches('*');
        let leaf = file.rsplit(['/', '\\']).next().unwrap_or(file);
        if (leaf == name || file == name)
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// 计算文件 SHA-256（小写十六进制）。
#[cfg(not(target_family = "wasm"))]
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = fs::File::open(path).map_err(|e| crate::i18n::tf("打开文件失败：{e}", &[("e", format!("{}", e))]))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| crate::i18n::tf("读取文件失败：{e}", &[("e", format!("{}", e))]))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// 用户取消下载的共享标记（圆徽进度环上的「取消」= 「本次稍后」，保留断点）。
#[derive(Clone, Debug, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn new() -> Self {
        Self::default()
    }

    /// 取消下载；已下载的 `.part` 分片保留，下次可断点续传。
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// 用户主动取消下载时的错误文案；调用方据此回到「稍后」而不是失败。
pub const CANCELLED: &str = "更新已取消，已下载的部分已保留，可随时继续";

/// 当前语言下的用户取消下载文案。
pub fn cancelled() -> &'static str {
    crate::i18n::t(CANCELLED)
}

/// 下载过程中的事件：进度（含总大小，未知为 None）与开始校验。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadEvent {
    Progress { received: u64, total: Option<u64> },
    Verifying,
}

/// 下载失败：`keep_part` 为 true 时保留 `.part` 分片，供下次断点续传。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadFailure {
    pub message: String,
    pub keep_part: bool,
}

impl DownloadFailure {
    fn retryable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            keep_part: true,
        }
    }

    fn fatal(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            keep_part: false,
        }
    }
}

/// 是否超过安装包硬上限（预检 Content-Length 与读取后复核共用）。
pub(super) fn exceeds_download_cap(bytes: u64) -> bool {
    bytes > MAX_DOWNLOAD_BYTES
}

/// 带进度回调、取消与断点续传能力的下载：
/// 写入 `.part` 后核对完整性，成功才改名为正式文件；取消/断网保留分片，
/// 下次从分片末尾用 `Range` 续传，不再从头下载整包。
#[cfg(not(target_family = "wasm"))]
pub fn download_with_progress(
    offer: &Offer,
    dir: &Path,
    cancel: &CancelFlag,
    on_event: &mut dyn FnMut(DownloadEvent),
) -> Result<PathBuf, DownloadFailure> {
    validate_asset_name(&offer.asset.name).map_err(DownloadFailure::fatal)?;
    validate_url(&offer.asset.url).map_err(DownloadFailure::fatal)?;
    validate_url(&offer.sums_url).map_err(DownloadFailure::fatal)?;
    let name = offer.asset.name.clone();
    let _ = fs::create_dir_all(dir);
    let dest = dir.join(&name);
    let tmp = dir.join(format!("{name}.part"));
    let result = download_inner(offer, &name, &tmp, &dest, cancel, on_event);
    match &result {
        Ok(()) => Ok(dest),
        Err(failure) => {
            if !failure.keep_part {
                let _ = fs::remove_file(&tmp);
            }
            let _ = fs::remove_file(&dest);
            Err(failure.clone())
        }
    }
}

#[cfg(not(target_family = "wasm"))]
fn download_inner(
    offer: &Offer,
    name: &str,
    tmp: &Path,
    dest: &Path,
    cancel: &CancelFlag,
    on_event: &mut dyn FnMut(DownloadEvent),
) -> Result<(), DownloadFailure> {
    let existing = fs::metadata(tmp).map(|m| m.len()).unwrap_or(0);
    let plan = resume_plan(existing, offer.asset.size);
    let mut received = match plan {
        ResumePlan::Fresh => 0,
        ResumePlan::Resume(_) | ResumePlan::Complete => existing,
    };
    let mut total = offer.asset.size;
    let mut append = matches!(plan, ResumePlan::Resume(_));
    if matches!(plan, ResumePlan::Fresh) && existing > 0 {
        // 分片比声明总大小还大：旧残留，直接清掉重下。
        let _ = fs::remove_file(tmp);
        received = 0;
    }
    if !matches!(plan, ResumePlan::Complete) {
        let range_from = if append { Some(received) } else { None };
        let fetched = call_following_ranged(&offer.asset.url, &download_agent(), false, range_from, &[]);
        match fetched {
            Ok(resp) => {
                if cancel.is_cancelled() {
                    return Err(DownloadFailure::retryable(cancelled()));
                }
                let status = resp.status();
                // 服务器忽略 Range 返回 200：只能从头写，避免把整包追加到旧分片后面。
                if append && status != 206 {
                    append = false;
                    received = 0;
                }
                let chunk_len = resp
                    .header("Content-Length")
                    .and_then(|v| v.trim().parse::<u64>().ok());
                total = if append {
                    chunk_len.map(|len| received + len)
                } else {
                    chunk_len
                };
                if let Some(declared) = total {
                    if exceeds_download_cap(declared) {
                        return Err(DownloadFailure::fatal(crate::i18n::tf("更新包体积（{declared} 字节）超过下载上限（{MAX_DOWNLOAD_BYTES} 字节），已取消下载", &[("declared", format!("{}", declared)), ("MAX_DOWNLOAD_BYTES", format!("{}", MAX_DOWNLOAD_BYTES))])));
                    }
                }
                on_event(DownloadEvent::Progress { received, total });
                let mut file = {
                    let mut options = fs::OpenOptions::new();
                    options.create(true).write(true);
                    if append {
                        options.append(true);
                    } else {
                        options.truncate(true);
                    }
                    options
                        .open(tmp)
                        .map_err(|_| DownloadFailure::retryable(crate::i18n::t("无法创建下载文件，请检查磁盘空间")))?
                };
                let mut reader = resp.into_reader().take(MAX_DOWNLOAD_BYTES + 1);
                let mut buf = [0u8; 64 * 1024];
                let mut last_emit = Instant::now();
                loop {
                    if cancel.is_cancelled() {
                        return Err(DownloadFailure::retryable(cancelled()));
                    }
                    let n = match reader.read(&mut buf) {
                        Ok(n) => n,
                        Err(_) => {
                            return Err(DownloadFailure::retryable(
                                crate::i18n::t("下载过程中网络中断，已保留已下载部分，可断点续传"),
                            ))
                        }
                    };
                    if n == 0 {
                        break;
                    }
                    received += n as u64;
                    if file.write_all(&buf[..n]).is_err() {
                        return Err(DownloadFailure::retryable(
                            crate::i18n::t("无法写入下载文件，请检查磁盘空间后重试"),
                        ));
                    }
                    // 界面只需要约 20Hz 的进度：分片事件按 50ms 节流，收尾再补一次。
                    if last_emit.elapsed() >= Duration::from_millis(50) {
                        last_emit = Instant::now();
                        on_event(DownloadEvent::Progress { received, total });
                    }
                }
                if file.flush().and_then(|_| file.sync_all()).is_err() {
                    return Err(DownloadFailure::retryable(
                        crate::i18n::t("无法写入下载文件，请检查磁盘空间后重试"),
                    ));
                }
                on_event(DownloadEvent::Progress { received, total });
            }
            Err(error) if error == RANGE_ALREADY_COMPLETE => {
                // 分片已完整：直接进入校验。
            }
            Err(error) => {
                return Err(DownloadFailure::retryable(crate::i18n::tf("下载更新包失败：{error}", &[("error", format!("{}", error))])));
            }
        }
    }
    let written = fs::metadata(tmp).map(|m| m.len()).unwrap_or(0);
    if exceeds_download_cap(written) {
        return Err(DownloadFailure::fatal(crate::i18n::tf("更新包下载超过上限（{written} > {MAX_DOWNLOAD_BYTES} 字节），已删除不完整文件", &[("written", format!("{}", written)), ("MAX_DOWNLOAD_BYTES", format!("{}", MAX_DOWNLOAD_BYTES))])));
    }
    if cancel.is_cancelled() {
        return Err(DownloadFailure::retryable(cancelled()));
    }
    let sums = http_get_text(&offer.sums_url)
        .map_err(|e| DownloadFailure::retryable(crate::i18n::tf("读取更新校验信息失败：{e}", &[("e", format!("{}", e))])))?;
    let expected = find_sha256(&sums, name).ok_or_else(|| {
        DownloadFailure::fatal(crate::i18n::t("更新信息不完整（缺少校验文件），请稍后重试"))
    })?;
    if cancel.is_cancelled() {
        return Err(DownloadFailure::retryable(cancelled()));
    }
    on_event(DownloadEvent::Verifying);
    let actual =
        sha256_file(tmp).map_err(|_| DownloadFailure::fatal(crate::i18n::t("读取更新包失败，请稍后重试")))?;
    if actual != expected {
        return Err(DownloadFailure::fatal(
            crate::i18n::t("更新包下载不完整或已损坏，请重试"),
        ));
    }
    fs::rename(tmp, dest).map_err(|_| {
        DownloadFailure::retryable(crate::i18n::t("保存更新包失败，请检查磁盘空间后重试"))
    })?;
    Ok(())
}

/// 网页演示没有安装包下载。
#[cfg(target_family = "wasm")]
pub fn download_with_progress(
    _offer: &Offer,
    _dir: &Path,
    _cancel: &CancelFlag,
    _on_event: &mut dyn FnMut(DownloadEvent),
) -> Result<PathBuf, DownloadFailure> {
    Err(DownloadFailure::fatal(crate::i18n::t("网页演示版不支持下载更新")))
}

