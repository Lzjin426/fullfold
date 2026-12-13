//! `fullfold-cli dev-samples`：开发版测试样例的播种 / 重置 / 状态（仅开发版构建）。

use std::path::PathBuf;

use fullfold_core::{dev_samples, Backend, Fullfold};

use crate::errors::{CliError, Result};

/// 帮助文本。
pub const HELP: &str = "\
用法：fullfold-cli dev-samples [--seed|--reset|--status] [--engines <目录>] [--json]

开发版测试样例（仅开发版构建内置；正式版没有该命令）：
  --seed     补齐样例（默认动作）：空白/pure 样例库种入 2 篇图文剪藏、12 张图片与 1 段短视频
  --reset    按清单精确删除样例并移除清单，不碰手动条目
  --status   显示清单摘要（版本 / 条目数 / 视频状态 / 跳过项）
  --engines  视频引擎目录（缺省取 FULLFOLD_ENGINES_DIR，再回退本机数据目录）

样例统一打标签 dev-samples。视频需要本机已有 ffmpeg（libopenh264 + aac），缺失时按约定跳过。
";

/// 子命令入口。
pub fn run(args: Vec<String>, library: &Fullfold, json: bool) -> Result<()> {
    let mut action = "seed";
    let mut engines: Option<PathBuf> = std::env::var_os("FULLFOLD_ENGINES_DIR").map(PathBuf::from);
    let mut index = 0usize;
    while index < args.len() {
        match args[index].as_str() {
            "--seed" => action = "seed",
            "--reset" => action = "reset",
            "--status" => action = "status",
            "--engines" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| CliError::Usage("--engines 需要一个目录".to_string()))?;
                engines = Some(PathBuf::from(value));
            }
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            other => {
                return Err(CliError::Usage(format!("dev-samples 未知参数：{other}")));
            }
        }
        index += 1;
    }
    let engines_dir = engines.unwrap_or_else(default_engines_dir);
    let ffmpeg = dev_samples::find_ffmpeg(&engines_dir);

    match action {
        "reset" => {
            let removed = library.dev_samples_reset()?;
            if json {
                println!("{}", serde_json::json!({"ok": true, "removed": removed}));
            } else {
                println!("已移除 {removed} 条样例（仅清单内条目，手动内容未动）");
            }
        }
        "status" => match library.dev_samples_manifest() {
            Some(manifest) => {
                if json {
                    println!("{}", serde_json::to_string(&manifest).unwrap_or_default());
                } else {
                    println!(
                        "样例版本 {} · 条目 {} 条 · 视频 {} · 清单 {}",
                        manifest.version,
                        manifest.items.len(),
                        manifest.video,
                        manifest.created_at
                    );
                    for skipped in &manifest.skipped {
                        println!("跳过：{skipped}");
                    }
                }
            }
            None => {
                if json {
                    println!("{}", serde_json::json!({"ok": true, "manifest": null}));
                } else {
                    println!("还没有样例清单（运行 dev-samples --seed 播种）");
                }
            }
        },
        _ => {
            let outcome = library.dev_samples_seed(ffmpeg.as_deref())?;
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "status": outcome.status.as_str(),
                        "seeded": outcome.seeded,
                        "video": outcome.video.as_str(),
                        "skipped": outcome.skipped,
                        "total_samples": outcome.total_samples,
                    })
                );
            } else {
                match outcome.status {
                    dev_samples::DevSeedStatus::Seeded => {
                        println!(
                            "已种入 {} 条样例（视频：{}）",
                            outcome.seeded,
                            outcome.video.as_str()
                        );
                    }
                    dev_samples::DevSeedStatus::UpToDate => {
                        println!("样例清单已是最新（{} 条），未重复种入", outcome.total_samples);
                    }
                    dev_samples::DevSeedStatus::SkippedNonEmpty => {
                        println!("库里有非样例条目，自动模式不写入；需要重置样例请用 dev-samples --reset");
                    }
                }
                for skipped in &outcome.skipped {
                    println!("跳过：{skipped}");
                }
            }
        }
    }
    Ok(())
}

/// 默认引擎目录：开发版优先 `fullfold-dev`，其次正式版目录，最后仓库相对路径。
fn default_engines_dir() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let base = PathBuf::from(local);
        let dev = base.join("fullfold-dev").join("engines");
        if dev.exists() {
            return dev;
        }
        return base.join("fullfold").join("engines");
    }
    if let Some(home) = std::env::var_os("HOME") {
        let dev = PathBuf::from(&home)
            .join("Library")
            .join("Application Support")
            .join("fullfold-dev")
            .join("engines");
        if dev.exists() {
            return dev;
        }
        return PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("fullfold")
            .join("engines");
    }
    PathBuf::from("engines")
}
