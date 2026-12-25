//! Agent 工作区 Shell。
//!
//! 命令固定在工作区目录执行，不继承应用密钥环境；命令文本中的绝对路径和 `..`
//! 会直接拒绝。这里的边界是受控工作目录和命令参数校验，不等同于完整 OS 沙箱。

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::process::hidden_command;

const MAX_COMMAND_BYTES: usize = 32 * 1024;
const MAX_OUTPUT_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShellRunResult {
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub truncated: bool,
    pub elapsed_ms: u64,
    pub workspace: String,
}

pub fn run_shell_in_workspace(
    command: &str,
    timeout: Duration,
    workspace: &Path,
    extra_env: &[(&str, &str)],
) -> Result<ShellRunResult, String> {
    let command = command.trim();
    validate_shell_command(command)?;
    let started = Instant::now();
    let mut process = shell_command(command);
    process
        .current_dir(workspace)
        .env_clear()
        .env("HOME", workspace)
        .env("USERPROFILE", workspace)
        .env("SDW_WORKSPACE_ROOT", workspace)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Ok(path) = std::env::var("PATH") {
        process.env("PATH", path);
    }
    #[cfg(windows)]
    {
        if let Ok(root) = std::env::var("SYSTEMROOT") {
            process.env("SYSTEMROOT", root);
        }
        if let Ok(root) = std::env::var("WINDIR") {
            process.env("WINDIR", root);
        }
    }
    for (key, value) in extra_env {
        process.env(key, value);
    }

    let mut child = process
        .spawn()
        .map_err(|error| format!("启动 Shell 失败: {error}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法读取 Shell stdout".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "无法读取 Shell stderr".to_string())?;
    let stdout_reader = spawn_reader(stdout, MAX_OUTPUT_BYTES);
    let stderr_reader = spawn_reader(stderr, MAX_OUTPUT_BYTES);

    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => {
                let _ = child.kill();
                break child.wait().ok();
            }
        }
        if started.elapsed() >= timeout {
            timed_out = true;
            let _ = child.kill();
            break child.wait().ok();
        }
        thread::sleep(Duration::from_millis(10));
    };

    let (stdout, stdout_truncated) = stdout_reader
        .join()
        .unwrap_or_else(|_| (String::new(), true));
    let (stderr, stderr_truncated) = stderr_reader
        .join()
        .unwrap_or_else(|_| (String::new(), true));
    let exit_code = status.and_then(|status| status.code());
    Ok(ShellRunResult {
        ok: !timed_out && exit_code == Some(0),
        exit_code,
        stdout,
        stderr,
        timed_out,
        truncated: stdout_truncated || stderr_truncated,
        elapsed_ms: started.elapsed().as_millis() as u64,
        workspace: workspace.to_string_lossy().into_owned(),
    })
}

fn shell_command(command: &str) -> Command {
    #[cfg(windows)]
    {
        let mut process =
            hidden_command(std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string()));
        process.arg("/C").arg(command);
        process
    }
    #[cfg(not(windows))]
    {
        let mut process = hidden_command("/bin/sh");
        process.arg("-c").arg(command);
        process
    }
}

fn validate_shell_command(command: &str) -> Result<(), String> {
    if command.is_empty() {
        return Err("Shell 命令不能为空".into());
    }
    if command.len() > MAX_COMMAND_BYTES {
        return Err(format!("Shell 命令超过 {MAX_COMMAND_BYTES} 字节上限"));
    }
    if command.contains('\0') {
        return Err("Shell 命令包含非法 NUL 字符".into());
    }
    if command.contains("$(") || command.contains('`') || command.contains("${") {
        return Err("Shell 命令不能使用命令替换或变量展开容器".into());
    }
    for raw in command.split_whitespace() {
        let token = raw.trim_matches(|ch: char| {
            matches!(
                ch,
                ';' | ',' | '&' | '|' | '(' | ')' | '<' | '>' | '{' | '}' | '[' | ']' | '\'' | '"'
            )
        });
        if token.is_empty() || matches!(token, "." | "-" | "--") {
            continue;
        }
        for segment in token.split('=') {
            let segment = segment.trim_matches(['\'', '"']);
            if segment.is_empty() {
                continue;
            }
            if segment.starts_with('/') || segment.starts_with('~') {
                return Err(format!("Shell 不能访问工作区外路径: {raw}"));
            }
            let bytes = segment.as_bytes();
            if bytes.len() >= 3
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && matches!(bytes[2], b'/' | b'\\')
            {
                return Err(format!("Shell 不能访问工作区外路径: {raw}"));
            }
            let normalized = segment.replace('\\', "/");
            if normalized.split('/').any(|part| part == "..") {
                return Err(format!("Shell 路径不能包含 ..: {raw}"));
            }
        }
    }
    Ok(())
}

fn spawn_reader<R: Read + Send + 'static>(
    mut reader: R,
    limit: usize,
) -> thread::JoinHandle<(String, bool)> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut truncated = false;
        let mut buffer = [0u8; 8 * 1024];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    if bytes.len() < limit {
                        let take = (limit - bytes.len()).min(read);
                        bytes.extend_from_slice(&buffer[..take]);
                    }
                    if read > 0 && bytes.len() >= limit {
                        truncated = true;
                    }
                }
                Err(_) => {
                    truncated = true;
                    break;
                }
            }
        }
        (String::from_utf8_lossy(&bytes).into_owned(), truncated)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_escape_paths_before_spawning() {
        assert!(validate_shell_command("rm -rf /").is_err());
        assert!(validate_shell_command("cat ../secret").is_err());
        assert!(validate_shell_command("cat C:\\Windows\\win.ini").is_err());
        assert!(validate_shell_command("cat \"/etc/passwd\"").is_err());
        assert!(validate_shell_command("cat '../secret'").is_err());
        assert!(validate_shell_command("cat --file=/etc/passwd").is_err());
        assert!(validate_shell_command("cat $(printf /etc/passwd)").is_err());
        assert!(validate_shell_command("printf ok").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn runs_inside_workspace_without_inheriting_secrets() {
        let root = std::env::temp_dir().join(format!("sdw-shell-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let result = run_shell_in_workspace(
            "printf '%s|%s' \"$PWD\" \"$HOME\"",
            Duration::from_secs(5),
            &root,
            &[("SDW_DATABASE", root.join("db.sqlite").to_str().unwrap())],
        )
        .unwrap();
        assert!(result.ok);
        assert!(result.stdout.contains(&root.to_string_lossy().to_string()));
        let _ = std::fs::remove_dir_all(root);
    }
}
