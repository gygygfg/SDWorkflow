//! Agent 工程工作区。
//!
//! 每个工程固定使用 `$SDW_HOME/agent-workspaces/<project_id>`。所有文件工具都把
//! 相对路径解析到这个根目录内，并拒绝绝对路径、`..` 与符号链接逃逸。

use std::fs;
use std::path::{Path, PathBuf};

use sdw_domain::ids::ProjectId;

const SUBDIRS: &[&str] = &[
    "database",
    "inputs",
    "outputs",
    "platforms",
    "resources",
    "scripts",
    "tmp",
    "workflows",
];

pub struct ProjectWorkspace {
    root: PathBuf,
}

impl ProjectWorkspace {
    pub fn open(home: &Path, project_id: &ProjectId) -> Result<Self, String> {
        let root = workspace_root(home, project_id);
        fs::create_dir_all(&root)
            .map_err(|error| format!("创建 Agent 工作区失败（{}）：{error}", root.display()))?;
        for name in SUBDIRS {
            fs::create_dir_all(root.join(name))
                .map_err(|error| format!("创建工作区目录 {name} 失败：{error}"))?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&root, fs::Permissions::from_mode(0o700));
            for name in SUBDIRS {
                let _ = fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o700));
            }
        }
        let root = root
            .canonicalize()
            .map_err(|error| format!("解析 Agent 工作区失败：{error}"))?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn resolve(&self, relative: &str, for_write: bool) -> Result<PathBuf, String> {
        if relative.contains('\0') {
            return Err("路径包含非法字符".into());
        }
        let normalized = relative.trim().replace('\\', "/");
        if normalized.starts_with('/') {
            return Err("只能使用工作区内的相对路径".into());
        }
        let mut parts = Vec::new();
        for part in normalized.split('/') {
            if part.is_empty() || part == "." {
                continue;
            }
            if part == ".." {
                return Err("路径不能包含 ..".into());
            }
            if part.contains(':') || part.contains('\0') {
                return Err("路径包含不支持的字符".into());
            }
            parts.push(part);
        }
        let candidate = if parts.is_empty() {
            self.root.clone()
        } else {
            let mut path = self.root.clone();
            for part in parts {
                path.push(part);
            }
            path
        };

        if candidate.exists() {
            let canonical = candidate
                .canonicalize()
                .map_err(|error| format!("解析路径失败：{error}"))?;
            if !canonical.starts_with(&self.root) {
                return Err("路径超出当前工作空间".into());
            }
            return Ok(canonical);
        }
        if !for_write {
            return Err(format!("工作区内文件不存在：{relative}"));
        }

        let mut ancestor = candidate.parent();
        let mut canonical_ancestor = None;
        while let Some(path) = ancestor {
            if path.exists() {
                let canonical = path
                    .canonicalize()
                    .map_err(|error| format!("解析父目录失败：{error}"))?;
                if !canonical.starts_with(&self.root) {
                    return Err("路径超出当前工作空间".into());
                }
                canonical_ancestor = Some(canonical);
                break;
            }
            ancestor = path.parent();
        }
        if canonical_ancestor.is_none() {
            return Err("无法定位工作区父目录".into());
        }
        if let Some(parent) = candidate.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建文件所在目录失败：{error}"))?;
            let canonical_parent = parent
                .canonicalize()
                .map_err(|error| format!("解析新建目录失败：{error}"))?;
            if !canonical_parent.starts_with(&self.root) {
                return Err("路径超出当前工作空间".into());
            }
        }
        Ok(candidate)
    }

    pub fn platform_login_script_path(&self, platform: &str) -> Result<PathBuf, String> {
        validate_platform_id(platform)?;
        Ok(self.root.join("platforms").join(platform).join("login.js"))
    }
}

pub fn workspace_root(home: &Path, project_id: &ProjectId) -> PathBuf {
    home.join("agent-workspaces").join(project_id.as_str())
}

pub fn ensure_platform_login_script(
    home: &Path,
    project_id: &ProjectId,
    platform: &str,
) -> Result<PathBuf, String> {
    let workspace = ProjectWorkspace::open(home, project_id)?;
    let path = workspace.platform_login_script_path(platform)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建平台登录脚本目录失败：{error}"))?;
    }
    if !path.exists() {
        let platform_json = serde_json::to_string(platform).unwrap_or_else(|_| "\"\"".into());
        let starter = format!(
            "// SDWorkflow 平台登录脚本。内置 Agent 可在当前工作空间内修改此文件。\n\
             // 脚本在平台登录页导航完成后执行；Cookie 登录态由 SDWorkflow 通过 CDP 验证。\n\
             (() => {{\n\
               const platform = {platform_json};\n\
               window.__sdwLoginHelper = {{ platform, startedAt: Date.now() }};\n\
             }})();\n"
        );
        fs::write(&path, starter).map_err(|error| format!("写入平台登录脚本失败：{error}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        }
    }
    Ok(path)
}

fn validate_platform_id(platform: &str) -> Result<(), String> {
    if platform.is_empty()
        || !platform
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err("平台 ID 不合法".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_rejects_escape_paths_and_symlinks() {
        let home = std::env::temp_dir().join(format!(
            "sdw-workspace-test-{}",
            sdw_domain::ids::ProjectId::new()
        ));
        let project_id = ProjectId::new();
        let workspace = ProjectWorkspace::open(&home, &project_id).unwrap();
        assert!(workspace.resolve("../other", false).is_err());
        assert!(workspace.resolve("/etc/passwd", false).is_err());
        assert!(workspace.resolve("C:\\Windows\\system.ini", false).is_err());
        workspace.resolve("outputs/result.txt", true).unwrap();

        #[cfg(unix)]
        {
            let outside = home.join("outside");
            fs::create_dir_all(&outside).unwrap();
            std::os::unix::fs::symlink(&outside, workspace.root().join("linked")).unwrap();
            assert!(workspace.resolve("linked/leak.txt", true).is_err());
        }
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn login_script_is_project_scoped_and_not_overwritten() {
        let home = std::env::temp_dir().join(format!(
            "sdw-login-script-test-{}",
            sdw_domain::ids::ProjectId::new()
        ));
        let project_id = ProjectId::new();
        let path = ensure_platform_login_script(&home, &project_id, "douyin").unwrap();
        assert!(path.starts_with(home.join("agent-workspaces").join(project_id.as_str())));
        fs::write(&path, "// agent updated\n").unwrap();
        let again = ensure_platform_login_script(&home, &project_id, "douyin").unwrap();
        assert_eq!(fs::read_to_string(again).unwrap(), "// agent updated\n");
        let _ = fs::remove_dir_all(home);
    }
}
