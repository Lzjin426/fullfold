//! `fullfold-cli` 入口：解析全局选项、检查设置开关、打开图库并分发命令。

mod args;
mod commands;
#[cfg(fullfold_dev_edition)]
mod dev_samples_command;
mod errors;
mod guide;
mod help;
mod output;
mod settings;
mod video_commands;

use args::parse_globals;
use errors::{CliError, Result};

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let json_hint = argv.iter().any(|arg| arg == "--json");
    let code = match run(argv) {
        Ok(()) => 0,
        Err(error) => {
            report(&error, json_hint);
            error.code()
        }
    };
    std::process::exit(code);
}

fn run(argv: Vec<String>) -> Result<()> {
    let (globals, rest) = parse_globals(argv)?;

    if globals.version {
        // 开发版构建追加 `-dev+g<短 sha>[.dirty]`，与设置页保持一致；正式版原样。
        let dev = matches!(option_env!("FULLFOLD_DEV_EDITION"), Some("1"));
        println!(
            "fullfold-cli {}",
            fullfold_core::version::display_version(env!("CARGO_PKG_VERSION"), dev)
        );
        return Ok(());
    }
    if globals.help {
        println!("{}", help::main_text());
        return Ok(());
    }
    let Some(command) = rest.first().cloned() else {
        println!("{}", help::main_text());
        return Ok(());
    };
    let command_args = rest[1..].to_vec();

    // 版本、帮助与指南不受设置开关限制，方便检测安装。
    // 先处理 --help，保证 `guide --help` 显示帮助而不是整份指南。
    if command_args.iter().any(|arg| arg == "--help" || arg == "-h") {
        if let Some(text) = help::for_command(&command) {
            println!("{text}");
            return Ok(());
        }
    }
    if command == "guide" {
        if !command_args.is_empty() {
            return Err(CliError::Usage(
                "guide 不接受参数：fullfold-cli guide".to_string(),
            ));
        }
        print!("{}", guide::GUIDE);
        return Ok(());
    }

    // 开发版测试样例：仅开发版构建编入；正式版按未知命令报错。
    #[cfg(fullfold_dev_edition)]
    if command == "dev-samples" {
        let settings = settings::load(globals.config.as_deref());
        let library = commands::open_library(globals.library, &settings, false)?;
        return dev_samples_command::run(command_args, &library, globals.json);
    }
    let settings = settings::load(globals.config.as_deref());
    fullfold_core::net::set_proxy_config(settings.proxy_config());
    if !settings.cli_enabled {
        return Err(CliError::Disabled);
    }
    let read_only = commands::library_read_only(&command, &command_args);
    if !read_only && !settings.cli_write_enabled {
        return Err(CliError::WriteDisabled);
    }
    let backend = commands::open_library(globals.library, &settings, read_only)?;
    commands::run(&command, command_args, &backend, globals.json)
}

fn report(error: &CliError, json: bool) {
    if json {
        let payload = serde_json::json!({
            "ok": false,
            "error": {
                "code": error.kind(),
                "message": error.to_string(),
            },
        });
        eprintln!("{payload}");
    } else {
        eprintln!("错误：{error}");
    }
}
