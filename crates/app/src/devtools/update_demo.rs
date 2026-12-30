use std::path::PathBuf;

use crate::update;

/// devtools / 截图专用：用 `FULLFOLD_UPDATE_SCENE` 把更新状态钉在某个场景，
/// 不联网、不安装，仅用于核对浅色/深色下的圆徽、轻浮卡与设置页视觉。
const DEMO_NOTES_SHORT: &str = r#"## 本次更新
- 修复 macOS 顶部菜单「检查更新…」跳到设置页的问题
- 更新完成后保留当前页面、选中条目与滚动位置

**提示**：下载与安装始终由你决定。"#;

const DEMO_NOTES_LONG: &str = r#"<!-- internal release draft -->
## 亮点
- 统一更新结果为居中模态卡片，标题、版本与安装包大小各有层级
* 支持 **粗体**、`行内代码` 与 [发布说明](https://example.com/fullfold/releases)
+ 关闭或点「稍后」只收起弹窗，保留当前页面、选中条目、滚动位置与搜索状态

### 修复
1. 修复 macOS 顶部菜单「检查更新…」自动跳转设置-关于页
2. 修复失败提示混入原始 Markdown 符号或反引号
3. 修复小窗口 1040×660 长更新说明撑破弹窗
4. 修复更新失败后缺少可重试入口
5. 修复已就绪更新缺少统一的重启确认视图
6. 修复安装包就绪时打开位置不明确
7. 修复安装失败后无法直接重试安装
8. 修复下载中状态与结果反馈重复展示
9. 修复低动态偏好下弹窗过渡拖影
10. 修复多处冗余空白与链接排版

see https://example.com/fullfold/changelog for details
> 旧版本更新后仍保留全部本地资料库与批注。"#;

const DEMO_NOTES_MARKDOWN: &str = r#"## 更新说明
- 支持 *斜体*、_下划线斜体_ 与 ~~删除线~~
- 预览 ![截图说明](https://example.com/a.png) 与 <https://example.com/docs>
> - 引用里的列表项
| 列1 | 列2 |
| --- | :---: |
| 值1 | **值2** |

<a href="https://example.com/a(b)">链接文字</a> · Tom&#x27;s &#x2F;path"#;

/// 受控更新场景（demo / devtools 截图与动作验收共用；不参与真实更新检查）。
pub(crate) fn demo_update_state_for_scene(scene: &str) -> Option<update::State> {
    let make_offer = |version: &str, notes: Option<String>| update::Offer {
        version: version.to_string(),
        tag: format!("v{version}"),
        asset: update::Asset {
            name: format!("Fullfold-v{version}-windows-x64-setup.exe"),
            url: "https://example.invalid/setup.exe".to_string(),
            size: Some(41_943_040),
        },
        sums_url: "https://example.invalid/SHA256SUMS.txt".to_string(),
        notes,
        page_url: None,
    };
    let offer = make_offer("0.1.3", None);
    let menu_offer = |notes: Option<&str>| make_offer("0.9.9", notes.map(str::to_string));
    let installer = PathBuf::from(
        "C:/Users/alice/AppData/Local/Temp/fullfold-updates/Fullfold-v0.1.3-windows-x64-setup.exe",
    );
    let menu_installer = PathBuf::from(
        "C:/Users/alice/AppData/Local/Temp/fullfold-updates/Fullfold-v0.9.9-windows-x64-setup.exe",
    );
    match scene.trim().to_ascii_lowercase().as_str() {
        "current" => Some(update::State::Current),
        "available" => Some(update::State::Available(offer)),
        "menu-available" | "menu-available-short" => {
            Some(update::State::Available(menu_offer(Some(DEMO_NOTES_SHORT))))
        }
        "menu-available-empty" => Some(update::State::Available(menu_offer(None))),
        "menu-available-long" => Some(update::State::Available(menu_offer(Some(DEMO_NOTES_LONG)))),
        "menu-available-markdown" => {
            Some(update::State::Available(menu_offer(Some(DEMO_NOTES_MARKDOWN))))
        }
        "downloading" => Some(update::State::Downloading {
            offer,
            // 约 64%：对齐轻量进度圆环的视觉验收样例。
            received: 26_843_546,
            total: Some(41_943_040),
        }),
        "verifying" => Some(update::State::Verifying { offer }),
        "ask" | "staged" | "staged-ask" => Some(update::State::Staged {
            version: "0.1.3".to_string(),
            path: installer,
        }),
        "menu-staged" | "menu-staged-ask" => Some(update::State::Staged {
            version: "0.9.9".to_string(),
            path: menu_installer,
        }),
        "ready" => Some(update::State::Ready {
            version: "0.1.3".to_string(),
            path: installer,
        }),
        "menu-ready" => Some(update::State::Ready {
            version: "0.9.9".to_string(),
            path: menu_installer,
        }),
        "installing" => Some(update::State::Installing {
            version: "0.1.3".to_string(),
            path: installer,
        }),
        "restarting" => Some(update::State::Restarting {
            version: "0.1.3".to_string(),
        }),
        "failed" | "failed-details" | "menu-failed" => Some(update::State::Failed(
            "连接更新服务器超时：Network Error: timed out connecting to update server".to_string(),
        )),
        "install-failed" | "install-failed-details" => Some(update::State::InstallFailed {
            version: "0.1.3".to_string(),
            path: installer,
            message: "无法启动安装程序（可能被系统拦截）".to_string(),
        }),
        "menu-install-failed" => Some(update::State::InstallFailed {
            version: "0.9.9".to_string(),
            path: menu_installer,
            message: "无法启动安装程序（可能被系统拦截）".to_string(),
        }),
        _ => None,
    }
}

pub(crate) fn demo_update_state() -> Option<update::State> {
    let scene = std::env::var("FULLFOLD_UPDATE_SCENE").ok()?;
    demo_update_state_for_scene(&scene)
}
