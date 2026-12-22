//! 统一子进程封装：Windows 自动附带 `CREATE_NO_WINDOW`，防止后台命令弹出控制台黑窗。

#[cfg(not(target_family = "wasm"))]
use std::ffi::OsStr;
#[cfg(not(target_family = "wasm"))]
use std::io::{self, Read, Write};
#[cfg(not(target_family = "wasm"))]
use std::process::{Command, ExitStatus, Stdio};
#[cfg(not(target_family = "wasm"))]
use std::time::{Duration, Instant};

/// Windows 禁止为子进程分配新控制台窗口的标志位。
#[cfg(target_os = "windows")]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 带超时捕获子进程输出的结果。
#[cfg(not(target_family = "wasm"))]
pub(crate) struct CapturedOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// 非 `BrokenPipe` 的 stdin 写入失败；保留给调用方在命令失败时优先诊断 stderr。
    pub stdin_write_error: Option<io::Error>,
}

/// 带超时执行子进程的失败类型。
#[cfg(not(target_family = "wasm"))]
pub(crate) enum CaptureError {
    Spawn(io::Error),
    Timeout(Duration),
    Wait(io::Error),
}

/// 供需要跨模块构造并交给 [`run_command_capture`] 的调用方使用的命令类型别名。
#[cfg(not(target_family = "wasm"))]
pub(crate) type ProcessCommand = Command;

/// 创建已配置好平台默认标志（Windows 下自动 `CREATE_NO_WINDOW`）的 `Command`。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn new_command(program: impl AsRef<OsStr>) -> ProcessCommand {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Windows：以原始未转义命令行参数执行子进程并等待退出码（自动附带 `CREATE_NO_WINDOW`）。
#[cfg(target_os = "windows")]
pub(crate) fn run_raw_arg_status(
    program: impl AsRef<OsStr>,
    raw_args: &str,
) -> io::Result<ExitStatus> {
    use std::os::windows::process::CommandExt;
    new_command(program).raw_arg(raw_args).status()
}

/// 分离启动子进程（标准流重定向到空设备，不等待退出、不阻塞调用线程）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn spawn_detached(cmd: &mut Command) -> io::Result<()> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

#[cfg(not(target_family = "wasm"))]
fn read_pipe(mut pipe: impl Read) -> Vec<u8> {
    let mut buf = Vec::new();
    let _ = pipe.read_to_end(&mut buf);
    buf
}

/// 带超时执行并并发排空 stdout/stderr，避免大输出写满管道导致父子互等死锁。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn run_capture(
    program: impl AsRef<OsStr>,
    args: &[&str],
    stdin_data: Option<&[u8]>,
    timeout: Duration,
) -> Result<CapturedOutput, CaptureError> {
    run_capture_in(None, program, args, stdin_data, timeout)
}

/// 同 [`run_capture`]，可指定子进程工作目录（Obsidian CLI 用库根目录定位目标库）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn run_capture_in(
    cwd: Option<&std::path::Path>,
    program: impl AsRef<OsStr>,
    args: &[&str],
    stdin_data: Option<&[u8]>,
    timeout: Duration,
) -> Result<CapturedOutput, CaptureError> {
    let mut cmd = new_command(program);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    cmd.args(args);
    run_command_capture(cmd, stdin_data, timeout)
}

/// 对已配置好的命令（含环境变量、原始参数或工作目录）带超时捕获输出。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn run_command_capture(
    mut cmd: Command,
    stdin_data: Option<&[u8]>,
    timeout: Duration,
) -> Result<CapturedOutput, CaptureError> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd.spawn().map_err(CaptureError::Spawn)?;

    // 子进程可能提前退出（如参数非法），此时写 stdin 会 BrokenPipe：
    // 保留非 BrokenPipe 写入错误，不吞掉 stderr 里的业务报错。
    let mut stdin_write_error: Option<io::Error> = None;
    if let Some(data) = stdin_data {
        if let Some(mut stdin) = child.stdin.take() {
            if let Err(e) = stdin.write_all(data) {
                if e.kind() != io::ErrorKind::BrokenPipe {
                    stdin_write_error = Some(e);
                }
            }
        }
    }

    let out_thread = child
        .stdout
        .take()
        .map(|pipe| std::thread::spawn(move || read_pipe(pipe)));
    let err_thread = child
        .stderr
        .take()
        .map(|pipe| std::thread::spawn(move || read_pipe(pipe)));

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(CaptureError::Timeout(timeout));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(CaptureError::Wait(e)),
        }
    };

    let stdout = out_thread
        .map(|handle| handle.join().unwrap_or_default())
        .unwrap_or_default();
    let stderr = err_thread
        .map(|handle| handle.join().unwrap_or_default())
        .unwrap_or_default();

    Ok(CapturedOutput {
        status,
        stdout,
        stderr,
        stdin_write_error,
    })
}
