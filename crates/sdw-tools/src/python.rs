//! 受控 Python 3 脚本执行。
//!
//! Agent 工具使用当前工程工作区，保留脚本与产物；临时入口仍供单测和环境自检使用。
//! 所有执行都采用最小环境变量、超时和输出上限，这不是完整 OS 沙箱。

use std::fs;
use std::io::Read;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::process::hidden_command;

const MAX_CODE_BYTES: usize = 24 * 1024;
const MAX_OUTPUT_BYTES: usize = 32 * 1024;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PythonRunResult {
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub truncated: bool,
    pub elapsed_ms: u64,
    pub workspace: String,
}

#[cfg(test)]
pub fn run_python(code: &str, timeout: Duration) -> Result<PythonRunResult, String> {
    let code = code.trim();
    if code.is_empty() {
        return Err("Python 代码不能为空".into());
    }
    if code.len() > MAX_CODE_BYTES {
        return Err(format!("Python 代码超过 {MAX_CODE_BYTES} 字节上限"));
    }
    if code.contains('\0') {
        return Err("Python 代码包含非法 NUL 字符".into());
    }
    let (program, prefix) = find_python()
        .ok_or_else(|| "未找到 Python 3；请安装 Python 或设置 SDW_PYTHON".to_string())?;
    let workdir = create_workdir()?;
    let script_path = workdir.join("script.py");
    let outcome = run_in_workdir(
        &program,
        &prefix,
        &workdir,
        &script_path,
        code,
        timeout,
        &[],
    );
    let _ = fs::remove_dir_all(&workdir);
    outcome
}

#[cfg(test)]
pub fn run_python_in_workspace(
    code: &str,
    timeout: Duration,
    workspace: &Path,
) -> Result<PythonRunResult, String> {
    run_python_in_workspace_with_env(code, timeout, workspace, &[])
}

pub fn run_python_in_workspace_with_env(
    code: &str,
    timeout: Duration,
    workspace: &Path,
    extra_env: &[(&str, &str)],
) -> Result<PythonRunResult, String> {
    let code = code.trim();
    if code.is_empty() {
        return Err("Python 代码不能为空".into());
    }
    if code.len() > MAX_CODE_BYTES {
        return Err(format!("Python 代码超过 {MAX_CODE_BYTES} 字节上限"));
    }
    if code.contains('\0') {
        return Err("Python 代码包含非法 NUL 字符".into());
    }
    let (program, prefix) = find_python()
        .ok_or_else(|| "未找到 Python 3；请安装 Python 或设置 SDW_PYTHON".to_string())?;
    fs::create_dir_all(workspace)
        .and_then(|()| fs::create_dir_all(workspace.join("outputs")))
        .and_then(|()| fs::create_dir_all(workspace.join("scripts")))
        .and_then(|()| fs::create_dir_all(workspace.join("tmp")))
        .map_err(|error| format!("准备 Agent 工作区失败: {error}"))?;
    let seq = TEMP_SEQ.fetch_add(1, Ordering::SeqCst);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let script_path = workspace
        .join("scripts")
        .join(format!("python-{}-{nanos}-{seq}.py", std::process::id()));
    run_in_workdir(
        &program,
        &prefix,
        workspace,
        &script_path,
        code,
        timeout,
        extra_env,
    )
}

fn run_in_workdir(
    program: &str,
    prefix: &[&str],
    workdir: &Path,
    script_path: &Path,
    code: &str,
    timeout: Duration,
    extra_env: &[(&str, &str)],
) -> Result<PythonRunResult, String> {
    fs::write(script_path, code).map_err(|error| format!("写入临时脚本失败: {error}"))?;
    let tmp_dir = workdir.join("tmp");
    let _ = fs::create_dir_all(&tmp_dir);
    let temp_root = if tmp_dir.is_dir() { &tmp_dir } else { workdir };

    let mut command = hidden_command(program);
    command
        .args(prefix)
        .arg("-I")
        .arg("-B")
        .arg("-X")
        .arg("utf8")
        .arg(script_path)
        .current_dir(workdir)
        .env_clear()
        .env("HOME", workdir)
        .env("USERPROFILE", workdir)
        .env("SDW_WORKSPACE_ROOT", workdir)
        .env("TMPDIR", temp_root)
        .env("TMP", temp_root)
        .env("TEMP", temp_root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    for (key, value) in extra_env {
        command.env(key, value);
    }
    for key in runtime_env_keys() {
        if let Ok(value) = std::env::var(key) {
            command.env(key, value);
        }
    }

    let started = Instant::now();
    let mut child = command
        .spawn()
        .map_err(|error| format!("启动 Python 失败: {error}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法读取 Python stdout".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "无法读取 Python stderr".to_string())?;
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
    let ok = !timed_out && exit_code == Some(0);

    Ok(PythonRunResult {
        ok,
        exit_code,
        stdout,
        stderr,
        timed_out,
        truncated: stdout_truncated || stderr_truncated,
        elapsed_ms: started.elapsed().as_millis() as u64,
        workspace: workdir.to_string_lossy().into_owned(),
    })
}

fn find_python() -> Option<(String, Vec<&'static str>)> {
    if let Ok(custom) = std::env::var("SDW_PYTHON") {
        let custom = custom.trim();
        if !custom.is_empty() && probe_python(custom, &[]) {
            return Some((custom.to_string(), Vec::new()));
        }
    }

    #[cfg(windows)]
    let candidates: &[(&str, &[&str])] = &[("python", &[]), ("py", &["-3"]), ("python3", &[])];
    #[cfg(not(windows))]
    let candidates: &[(&str, &[&str])] = &[("python3", &[]), ("python", &[])];

    for (program, prefix) in candidates {
        if probe_python(program, prefix) {
            return Some(((*program).to_string(), prefix.to_vec()));
        }
    }
    None
}

fn probe_python(program: &str, prefix: &[&str]) -> bool {
    hidden_command(program)
        .args(prefix)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn runtime_env_keys() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["SYSTEMROOT", "WINDIR"]
    }
    #[cfg(not(windows))]
    {
        &["LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH"]
    }
}

#[cfg(test)]
fn create_workdir() -> Result<PathBuf, String> {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::SeqCst);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "sdw-agent-python-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&path).map_err(|error| format!("创建临时目录失败: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o700));
    }
    Ok(path)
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
                        if take < read {
                            truncated = true;
                        }
                    } else {
                        truncated = true;
                    }
                }
                Err(_) => break,
            }
        }
        (String::from_utf8_lossy(&bytes).into_owned(), truncated)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_python_in_isolated_workdir() {
        if find_python().is_none() {
            return;
        }
        let result = run_python(
            "import os, sys\nprint(os.getcwd())\nprint('hello', file=sys.stderr)",
            Duration::from_secs(5),
        )
        .unwrap();
        assert!(result.ok, "{result:?}");
        assert!(result.stdout.contains("sdw-agent-python-"));
        assert!(result.stderr.contains("hello"));
        assert!(!result.timed_out);
    }

    #[test]
    fn workspace_run_preserves_scripts_and_outputs() {
        if find_python().is_none() {
            return;
        }
        let workspace = std::env::temp_dir().join(format!(
            "sdw-python-workspace-{}-{}",
            std::process::id(),
            TEMP_SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        let result = run_python_in_workspace(
            "from pathlib import Path\nPath('outputs/result.txt').write_text('ok', encoding='utf-8')\nprint(Path.cwd())",
            Duration::from_secs(5),
            &workspace,
        )
        .unwrap();
        assert!(result.ok, "{result:?}");
        assert!(result.stdout.contains(&workspace.display().to_string()));
        assert_eq!(
            fs::read_to_string(workspace.join("outputs/result.txt")).unwrap(),
            "ok"
        );
        let _ = fs::remove_dir_all(workspace);
    }

    #[test]
    fn times_out_and_reports_nonzero_exit() {
        if find_python().is_none() {
            return;
        }
        let timeout = run_python("import time\ntime.sleep(2)", Duration::from_millis(200)).unwrap();
        assert!(!timeout.ok);
        assert!(timeout.timed_out);

        let failed = run_python("raise SystemExit(3)", Duration::from_secs(5)).unwrap();
        assert!(!failed.ok);
        assert_eq!(failed.exit_code, Some(3));
        assert!(!failed.timed_out);
    }

    #[test]
    fn rejects_oversized_or_empty_code() {
        assert!(run_python("   ", Duration::from_secs(1)).is_err());
        assert!(run_python(&"x".repeat(MAX_CODE_BYTES + 1), Duration::from_secs(1)).is_err());
    }
}
