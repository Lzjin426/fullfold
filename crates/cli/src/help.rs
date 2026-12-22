//! 帮助文本。

pub const MAIN: &str = "\
Fullfold 命令行 —— 不启动桌面程序也能读写本地图库

用法：
  fullfold-cli [全局选项] <命令> [参数]

命令：
  status                     图库概况：路径、条目统计、文件夹与标签
  list                       列出条目（可带关键词）
  search <关键词…>           全文检索（多个词需同时命中）
  read <id>                  读取元信息、正文 Markdown、高亮与批注
  import <路径…>             导入本地图片或 Markdown 文章
  tag <id…>                  增删或替换标签
  folder <子命令>            列出 / 新建 / 重命名 / 删除文件夹，或归类条目
  archive <id…>              归档
  unarchive <id…>            取消归档（恢复为已整理）
  file <id…>                 整理：设为已整理，可同时归入文件夹
  note <id> [文字…]          写备注（--clear 清空）
  export-quiet <id>          导出为 Quiet 文档（Markdown 或 DocxXML）
  video-intake <url>         秒存网页视频（只存封面与元数据，不下载）
  video-download <id>        手动下载视频剪藏并升级为可离线播放
  video-engines [status|install]  查看 / 安装视频引擎（yt-dlp + ffmpeg）
  guide                      输出完整 AI 使用指南

全局选项：
  --library <路径>   指定图库根目录（默认取设置里的 last）
  --config <路径>    指定设置文件（也可用环境变量 FULLFOLD_CONFIG）
  --json             结构化 JSON 输出；错误 JSON 写到 stderr
  --version          版本号（不受设置开关限制）
  -h, --help         帮助

示例：
  fullfold-cli status
  fullfold-cli search \"设计 系统\" --space clips --limit 10
  fullfold-cli read cap_01j9x2k4m8q0r3s5t7v9w1y3z4 --max-chars 8000
  fullfold-cli import ./notes.md --tag 阅读清单 --folder 待读

注意：命令行默认关闭，需先在 Fullfold 设置中打开「命令行工具」；默认只读，
写命令需另外开启「允许 Agent 写入资料库」。不提供任何不可逆删除命令。
退出码：0 成功 / 1 运行错误 / 2 用法 / 3 图库不可用 / 4 找不到 / 5 命令行已关闭或未允许写入 / 6 不支持
";

pub fn for_command(command: &str) -> Option<&'static str> {
    Some(match command {
        "status" => "\
用法：fullfold-cli status

输出图库路径、条目总数、收件箱 / 归档 / 回收站统计、网页剪藏与图片分项统计、
收藏 / 未读 / 含高亮数量，以及文件夹和标签列表。
",
        "list" | "search" => "\
用法：fullfold-cli list [关键词…] [选项]
      fullfold-cli search <关键词…> [选项]

选项：
  --space <clips|gallery|all>     空间：网页剪藏 / 图库 / 全部（默认 all）
  --status <inbox|filed|archived|trashed>  状态（默认不含归档与回收站）
  --folder <id|名称>              文件夹（可重复；含子文件夹）
  --folder-id <fld_…>             按文件夹 ID 精确筛选（可重复；含子文件夹，避免同名查串）
  --tag <名称>                    标签（可重复，需同时满足）
  --color <#RRGGBB>               主色（可重复）
  --favorite                      只看收藏
  --unread                        只看未读
  --sort <added-desc|added-asc|title-asc|title-desc|size-desc|size-asc>
  --limit <数量>                  默认 20，最大 500
  --offset <数量>                 默认 0

示例：
  fullfold-cli list --space clips --status inbox
  fullfold-cli search \"本地优先\" --tag 设计 --limit 5 --json
",
        "read" => "\
用法：fullfold-cli read <id> [--max-chars <数量>]

输出条目元信息、全部划词高亮与批注，以及正文 Markdown（文章）。
--max-chars 默认 20000，按字符截断，0 表示不截断。
图片条目会给出原图路径。
",
        "import" => "\
用法：fullfold-cli import <路径…> [--tag <名称>]… [--folder <id|名称>]… [--note <文字>] [--title <标题>]

导入本地图片（png/jpg/webp/gif/bmp/tiff/ico）或 Markdown 文章（.md / .markdown / .txt）。
目录会递归导入其中的图片。整批失败项不会中断其余文件。
重复图片按 SHA-256 去重。
",
        "tag" => "\
用法：fullfold-cli tag <id…> [--add <名称>]… [--remove <名称>]… [--set <名称,名称>] [--clear]

--set 整体替换；--clear 清空。--set / --clear 不能与 --add / --remove 同时使用。
",
        "folder" => "\
用法：
  fullfold-cli folder list [--space <clips|gallery|all>]
  fullfold-cli folder create <名称> [--parent <id|名称>] [--space <clips|gallery>]
  fullfold-cli folder rename <id|名称> <新名称>
  fullfold-cli folder color <id|名称> <#RRGGBB|default>
  fullfold-cli folder delete <id|名称>
  fullfold-cli folder add <文件夹 id|名称> <id…>
  fullfold-cli folder remove <文件夹 id|名称> <id…>

删除文件夹不会删除条目。
颜色只接受 #RRGGBB，color default 恢复默认石板灰。
",
        "archive" => "\
用法：fullfold-cli archive <id…>

条目移入归档，不再出现在默认列表；可用 unarchive 恢复。
",
        "unarchive" => "\
用法：fullfold-cli unarchive <id…>

取消归档，状态恢复为「已整理」。
",
        "file" => "\
用法：fullfold-cli file <id…> [--folder <id|名称>]… [--remove-folder <id|名称>]… [--status <filed|inbox>]

整理条目：默认设为「已整理」，可同时归入 / 移出文件夹。
",
        "note" => "\
用法：fullfold-cli note <id> [文字…] [--clear]

写入备注；`--clear` 清空备注。文字里有空格时用引号。
",
        "export-quiet" => "\
用法：fullfold-cli export-quiet <id> --out <目录> [--format <md|xml>]

默认格式 md：写出一份 Quiet 可导入的 Markdown（图片同目录），含来源、备注、
划词高亮与批注。
--format xml：写出 DocxXML 富文本文档，图片放 <目录>/.assets/。
",
        "video-intake" => "\
用法：fullfold-cli video-intake <url> [--engines <目录>] [--cookie <请求头>]

秒存网页视频到剪藏栏：用 yt-dlp 探测标题 / 封面 / 时长后只写封面与元数据，
绝不触发视频下载。支持普通网页、X、微博、小红书。
同来源 URL 不重复入库。--cookie 只传给本次 yt-dlp 探测，不落盘。
",
        "video-download" => "\
用法：fullfold-cli video-download <id> [--engines <目录>] [--cookie <请求头>]

手动下载单条视频：yt-dlp 选最佳 mp4 合流 + ffmpeg remux faststart，
落盘为条目内的 files/original.mp4（临时文件 + 原子改名），完成后条目原地升级为可播放。
进度写到 stderr；--json 时 stdout 只输出最终结果。
检测到 DRM / 会员内容会明确拒绝；失败可重试。
",
        "video-engines" => "\
用法：fullfold-cli video-engines [status|install] [--engines <目录>] [--tool <yt-dlp|ffmpeg>]

status：查看引擎安装状态与下载体积；
install：按固定版本下载并校验 SHA-256（3 次退避重试、临时文件 + 原子 rename）。
已安装的引擎直接复用；安装目录默认 %LOCALAPPDATA%/fullfold/engines（可用 --engines 覆盖）。
",
        "guide" => "\
用法：fullfold-cli guide

输出内嵌的完整 AI 使用指南（同 skills/fullfold/references/guide.md）。
",
        _ => return None,
    })
}


/// 开发版专属命令段（正式版构建不编入）。
#[cfg(fullfold_dev_edition)]
const DEV_COMMANDS: &str = "  dev-samples [--seed|--reset|--status]  开发版测试样例：播种 / 重置 / 查看清单
";

/// 主帮助文本；开发版构建会列出 dev-samples，正式版与旧版完全一致。
pub fn main_text() -> String {
    #[cfg(fullfold_dev_edition)]
    {
        let mut text = MAIN.to_string();
        match text.find("  guide ") {
            Some(pos) => text.insert_str(pos, DEV_COMMANDS),
            None => text.push_str(DEV_COMMANDS),
        }
        text
    }
    #[cfg(not(fullfold_dev_edition))]
    {
        MAIN.to_string()
    }
}
