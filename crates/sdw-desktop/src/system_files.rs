//! 调用系统文件管理器打开导出目录，或定位某个导出文件。

use std::io::Read;
use std::path::Path;
#[cfg(not(target_os = "android"))]
use std::path::PathBuf;
#[cfg(not(target_os = "android"))]
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};

pub fn open_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("只允许打开 http/https 更新地址".into());
    }
    #[cfg(target_os = "android")]
    {
        return rune::android::open_url(trimmed)
            .map_err(|error| format!("打开系统浏览器失败：{error}"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new("rundll32.exe");
        command
            .arg("url.dll,FileProtocolHandler")
            .arg(trimmed)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000);
        return command
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("打开系统浏览器失败：{error}"));
    }
    #[cfg(target_os = "macos")]
    {
        return Command::new("open")
            .arg(trimmed)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("打开系统浏览器失败：{error}"));
    }
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
    {
        return Command::new("xdg-open")
            .arg(trimmed)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("打开系统浏览器失败：{error}"));
    }
    #[allow(unreachable_code)]
    Err("当前平台不支持打开系统浏览器".into())
}

/// 校验 APK 大小和 SHA-256 是否与桌面端已验签的更新清单一致。
pub fn verify_apk_update(
    path: &Path,
    expected_sha256: &str,
    expected_size: u64,
) -> Result<(), String> {
    validate_apk_update_metadata(expected_sha256, expected_size)?;
    let metadata =
        std::fs::metadata(path).map_err(|error| format!("读取移动端更新文件失败：{error}"))?;
    if !metadata.is_file() {
        return Err("移动端更新路径不是文件".into());
    }
    if metadata.len() != expected_size {
        return Err(format!(
            "移动端安装包大小不符：期望 {expected_size}，实际 {}",
            metadata.len()
        ));
    }
    let mut file =
        std::fs::File::open(path).map_err(|error| format!("打开移动端安装包失败：{error}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("读取移动端安装包失败：{error}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if !actual.eq_ignore_ascii_case(expected_sha256.trim()) {
        return Err("移动端安装包 SHA-256 与桌面端验签清单不一致".into());
    }
    Ok(())
}

/// 将已校验的本地 APK 交给 Android 系统安装器。
pub fn install_verified_apk(path: &Path) -> Result<(), String> {
    if path.extension().and_then(|value| value.to_str()) != Some("apk") {
        return Err("移动端更新文件不是 APK".into());
    }
    #[cfg(target_os = "android")]
    {
        let path = path
            .to_str()
            .ok_or_else(|| "移动端安装包路径不是有效 UTF-8".to_string())?;
        return rune::android::install_package(path)
            .map_err(|error| format!("启动系统安装器失败：{error}"));
    }
    #[cfg(not(target_os = "android"))]
    {
        Err("当前平台不支持直接安装 Android 更新包".into())
    }
}

pub(crate) fn validate_apk_update_metadata(
    expected_sha256: &str,
    expected_size: u64,
) -> Result<(), String> {
    let sha256 = expected_sha256.trim();
    if expected_size == 0 {
        return Err("移动端安装包大小不能为 0".into());
    }
    if sha256.len() != 64 || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("移动端安装包 SHA-256 必须是 64 位十六进制".into());
    }
    Ok(())
}

pub fn open_directory(path: &Path) -> Result<(), String> {
    if !path.is_dir() {
        return Err(format!("导出目录不存在：{}", path.display()));
    }
    #[cfg(target_os = "android")]
    {
        Err("手机端不能直接打开电脑上的导出目录，请在电脑端查看".into())
    }
    #[cfg(not(target_os = "android"))]
    {
        let target = absolute_path(path);
        #[cfg(windows)]
        if run_service_helper("--open-directory", &target).is_ok() {
            return Ok(());
        }
        spawn_directory(&target)
    }
}

pub fn reveal_file(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let _ = path;
        Err("手机端不能直接定位电脑上的导出文件，请在电脑端查看".into())
    }
    #[cfg(not(target_os = "android"))]
    {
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
}

#[cfg(not(target_os = "android"))]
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

#[cfg(not(target_os = "android"))]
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

#[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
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

    #[test]
    fn open_url_rejects_non_http_schemes() {
        assert!(open_url("file:///etc/passwd").is_err());
        assert!(open_url("javascript:alert(1)").is_err());
    }

    #[test]
    fn apk_update_verification_requires_matching_hash_and_size() {
        let path = std::env::temp_dir().join(format!(
            "sdw-apk-verify-{}-{}.apk",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let bytes = b"verified apk bytes";
        std::fs::write(&path, bytes).unwrap();
        let digest = Sha256::digest(bytes);
        let sha256: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();

        assert!(verify_apk_update(&path, &sha256, bytes.len() as u64).is_ok());
        assert!(verify_apk_update(&path, &"0".repeat(64), bytes.len() as u64).is_err());
        assert!(verify_apk_update(&path, &sha256, bytes.len() as u64 + 1).is_err());
        assert!(
            validate_apk_update_metadata(&sha256, 0).is_err(),
            "0 字节 APK 必须拒绝"
        );
        assert!(
            validate_apk_update_metadata("not-a-sha", 1).is_err(),
            "非法 SHA-256 必须拒绝"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn package_installer_rejects_non_apk_paths() {
        assert!(install_verified_apk(Path::new("update.zip")).is_err());
    }
}
