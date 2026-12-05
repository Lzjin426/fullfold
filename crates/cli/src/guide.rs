//! `guide` 子命令的内嵌指南。
//!
//! 与技能包 `skills/fullfold/references/guide.md` 是同一份文件，
//! 编译期嵌入，安装后不需要额外的资源文件。

pub const GUIDE: &str = include_str!("../../../skills/fullfold/references/guide.md");
