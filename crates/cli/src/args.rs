//! 极简参数解析：全局选项可出现在任意位置，其余参数交给子命令。

use std::path::PathBuf;

use crate::errors::{CliError, Result};

#[derive(Debug, Default)]
pub struct Globals {
    pub library: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub json: bool,
    pub version: bool,
    pub help: bool,
}

/// 拆出全局选项，返回（全局选项，命令与子命令参数）。
pub fn parse_globals(argv: Vec<String>) -> Result<(Globals, Vec<String>)> {
    let mut globals = Globals::default();
    let mut rest: Vec<String> = Vec::new();
    let mut index = 0usize;
    let mut after_dashdash = false;

    while index < argv.len() {
        let arg = argv[index].clone();
        index += 1;
        if after_dashdash {
            rest.push(arg);
            continue;
        }
        if arg == "--" {
            after_dashdash = true;
            rest.push(arg);
            continue;
        }
        let (name, inline) = {
            let (name, inline) = split_inline(&arg);
            (name.to_string(), inline)
        };
        match name.as_str() {
            "--library" => {
                let value = match inline {
                    Some(value) => value,
                    None => take_value(&argv, &mut index, "--library")?,
                };
                globals.library = Some(PathBuf::from(value));
            }
            "--config" => {
                let value = match inline {
                    Some(value) => value,
                    None => take_value(&argv, &mut index, "--config")?,
                };
                globals.config = Some(PathBuf::from(value));
            }
            "--json" => globals.json = true,
            "--version" | "-V" => globals.version = true,
            "--help" | "-h" if rest.is_empty() => globals.help = true,
            _ => rest.push(arg),
        }
    }
    Ok((globals, rest))
}

fn take_value(argv: &[String], index: &mut usize, flag: &str) -> Result<String> {
    let Some(value) = argv.get(*index) else {
        return Err(CliError::Usage(format!("选项 {flag} 需要一个值")));
    };
    *index += 1;
    Ok(value.clone())
}

fn split_inline(arg: &str) -> (&str, Option<String>) {
    if !arg.starts_with("--") {
        return (arg, None);
    }
    match arg.split_once('=') {
        Some((name, value)) => (name, Some(value.to_string())),
        None => (arg, None),
    }
}

/// 子命令参数游标；把 `--flag=value` 统一成两个词。
pub struct Rest {
    items: Vec<String>,
    pos: usize,
}

impl Rest {
    pub fn new(args: Vec<String>) -> Self {
        let mut items = Vec::with_capacity(args.len());
        let mut after_dashdash = false;
        for arg in args {
            if after_dashdash {
                items.push(arg);
                continue;
            }
            if arg == "--" {
                after_dashdash = true;
                items.push(arg);
                continue;
            }
            match split_inline(&arg) {
                (name, Some(value)) => {
                    items.push(name.to_string());
                    items.push(value);
                }
                _ => items.push(arg),
            }
        }
        Self { items, pos: 0 }
    }

    pub fn next(&mut self) -> Option<String> {
        let item = self.items.get(self.pos).cloned();
        if item.is_some() {
            self.pos += 1;
        }
        item
    }

    pub fn value(&mut self, flag: &str) -> Result<String> {
        self.next()
            .ok_or_else(|| CliError::Usage(format!("选项 {flag} 需要一个值")))
    }

    pub fn rest(&mut self) -> Vec<String> {
        let out = self.items[self.pos..].to_vec();
        self.pos = self.items.len();
        out
    }

    /// 剩余参数必须为空，否则报未知参数。
    pub fn finish(self, command: &str) -> Result<()> {
        if let Some(extra) = self.items.get(self.pos) {
            return Err(CliError::Usage(format!(
                "{command} 不认识参数：{extra}（运行 fullfold-cli {command} --help 查看用法）"
            )));
        }
        Ok(())
    }
}

/// 解析非负整数。
pub fn parse_usize(flag: &str, value: &str) -> Result<usize> {
    value
        .parse::<usize>()
        .map_err(|_| CliError::Usage(format!("{flag} 需要非负整数，收到：{value}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globals_are_split_out_anywhere() {
        let argv = vec![
            "list".to_string(),
            "--json".to_string(),
            "--library".to_string(),
            "D:/图库".to_string(),
            "--limit".to_string(),
            "5".to_string(),
        ];
        let (globals, rest) = parse_globals(argv).unwrap();
        assert!(globals.json);
        assert_eq!(globals.library, Some(PathBuf::from("D:/图库")));
        assert_eq!(rest, vec!["list", "--limit", "5"]);
    }

    #[test]
    fn inline_values_are_supported() {
        let (globals, rest) = parse_globals(vec!["--config=a.json".into(), "status".into()]).unwrap();
        assert_eq!(globals.config, Some(PathBuf::from("a.json")));
        assert_eq!(rest, vec!["status"]);
    }

    #[test]
    fn dashdash_stops_parsing() {
        let (globals, rest) = parse_globals(vec![
            "--".to_string(),
            "--json".to_string(),
            "status".to_string(),
        ])
        .unwrap();
        assert!(!globals.json);
        assert_eq!(rest, vec!["--", "--json", "status"]);
    }

    #[test]
    fn rest_splits_inline_values() {
        let mut rest = Rest::new(vec![
            "--max-chars=100".into(),
            "cap_1".into(),
            "--".into(),
            "-odd".into(),
        ]);
        assert_eq!(rest.next().as_deref(), Some("--max-chars"));
        assert_eq!(rest.value("--max-chars").unwrap(), "100");
        assert_eq!(rest.next().as_deref(), Some("cap_1"));
        assert_eq!(rest.next().as_deref(), Some("--"));
        assert_eq!(rest.rest(), vec!["-odd"]);
    }
}
