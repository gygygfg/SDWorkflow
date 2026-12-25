//! Agent 工具启动子进程时使用隐藏窗口标记，避免 Windows 闪出命令行窗口。

use std::ffi::OsStr;
use std::process::Command;

pub fn hidden_command(program: impl AsRef<OsStr>) -> Command {
    let command = Command::new(program);
    #[cfg(windows)]
    let command = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = command;
        command.creation_flags(CREATE_NO_WINDOW);
        command
    };
    command
}
