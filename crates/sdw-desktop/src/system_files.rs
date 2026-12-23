//! 调用系统文件管理器打开导出目录，或定位某个导出文件。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn open_directory(path: &Path) -> Result<(), String> {
    if !path.is_dir() {
        return Err(format!("导出目录不存在：{}", path.display()));
    }
    let target = absolute_path(path);
    #[cfg(windows)]
    if run_service_helper("--open-directory", &target).is_ok() {
        return Ok(());
    }
    spawn_directory(&target)
}

pub fn reveal_file(path: &Path) -> Result<(), String> {
    let target = existing_target(path)?;
    #[cfg(windows)]
    {
        if target.is_file() {
            if run_service_helper("--reveal-file", &target).is_ok() {
                return Ok(());
            }
            return spawn_explorer_select(&target);
        }
        if run_service_helper("--open-directory", &target).is_ok() {
            return Ok(());
        }
        return spawn_directory(&target);
    }
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("open");
        if target.is_file() {
            command.arg("-R").arg(&target);
        } else {
            command.arg(&target);
        }
        return spawn(command, &target);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let directory = if target.is_dir() {
            target.as_path()
        } else {
            target
                .parent()
                .ok_or_else(|| format!("无法定位文件所在目录：{}", target.display()))?
        };
        return spawn_directory(directory);
    }
    #[allow(unreachable_code)]
    Err("当前平台不支持打开文件管理器".into())
}

fn absolute_path(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        PathBuf::from(absolute.to_string_lossy().replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        absolute
    }
}

#[cfg(windows)]
pub(crate) fn locate_service_helper() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SDW_SERVICE_EXE") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let current = std::env::current_exe().ok()?;
    let directory = current.parent()?;
    ["sdwd.exe", "sdwd"]
        .into_iter()
        .map(|name| directory.join(name))
        .find(|candidate| candidate != &current && candidate.is_file())
}

fn existing_target(path: &Path) -> Result<PathBuf, String> {
    if path.exists() {
        return Ok(absolute_path(path));
    }
    if path.is_file() || path.extension().is_some() {
        let parent = path
            .parent()
            .filter(|parent| parent.is_dir())
            .ok_or_else(|| format!("导出文件及其目录都不存在：{}", path.display()))?;
        return Ok(absolute_path(parent));
    }
    Err(format!("导出路径不存在：{}", path.display()))
}

#[cfg(windows)]
fn run_service_helper(command_name: &str, target: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let helper = locate_service_helper().ok_or_else(|| "找不到同目录的 sdwd.exe".to_string())?;
    let status = Command::new(helper)
        .arg(command_name)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|error| format!("启动 Shell 辅助进程失败：{error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Shell 辅助进程退出：{status}"))
    }
}

#[cfg(windows)]
fn spawn(mut command: Command, _target: &Path) -> Result<(), String> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("启动文件资源管理器失败：{error}"))
}

#[cfg(windows)]
fn spawn_explorer_select(target: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    let mut command = Command::new("explorer.exe");
    command.raw_arg(explorer_select_argument(target));
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("启动文件资源管理器定位失败：{error}"))
}

#[cfg(any(windows, test))]
fn explorer_select_argument(target: &Path) -> String {
    let target = target.to_string_lossy().replace('/', "\\");
    format!("/select,\"{target}\"")
}

#[cfg(target_os = "macos")]
fn spawn(mut command: Command, _target: &Path) -> Result<(), String> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("启动 Finder 失败：{error}"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn spawn_directory(directory: &Path) -> Result<(), String> {
    let mut command = Command::new("xdg-open");
    command.arg(directory);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("启动文件管理器失败：{error}"))
}

#[cfg(windows)]
fn spawn_directory(directory: &Path) -> Result<(), String> {
    let mut command = Command::new("explorer.exe");
    command.arg(directory);
    spawn(command, directory)
}

#[cfg(target_os = "macos")]
fn spawn_directory(directory: &Path) -> Result<(), String> {
    let mut command = Command::new("open");
    command.arg(directory);
    spawn(command, directory)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_paths_are_reported_instead_of_launching_a_file_manager() {
        let missing = std::env::temp_dir().join("sdw-missing-export-dir-for-test");
        let _ = std::fs::remove_file(&missing);
        assert!(open_directory(&missing).is_err());
        assert!(reveal_file(&missing).is_err());
    }

    #[test]
    fn reveal_falls_back_to_the_parent_when_the_file_was_removed() {
        let root = std::env::temp_dir().join(format!(
            "sdw-system-files-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let removed = root.join("gone.mp4");
        let target = existing_target(&removed).unwrap();
        assert_eq!(target, absolute_path(&root));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn explorer_select_argument_quotes_paths_with_spaces() {
        assert_eq!(
            explorer_select_argument(Path::new(r"C:\Users\A B\pack.zip")),
            r#"/select,"C:\Users\A B\pack.zip""#
        );
        assert_eq!(
            explorer_select_argument(Path::new("C:/Users/A B/pack.zip")),
            r#"/select,"C:\Users\A B\pack.zip""#
        );
    }
}
