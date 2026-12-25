//! 把剪映导出草稿装进本机剪映草稿库，并拉起剪映自动打开。
//!
//! 服务端已经展开了一份草稿目录，但草稿里的媒体路径仍指向 `$SDW_HOME/exports`。
//! 安装时会把媒体路径重写到剪映草稿库中的新目录，补齐媒体池并同步
//! `root_meta_info.json`；启动时把草稿目录作为启动参数传入，Windows 再以
//! UIAutomation 打开首页卡片作为不同剪映版本的回退。

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use uuid::Uuid;

const DRAFT_INFO: &str = "draft_info.json";
const DRAFT_CONTENT: &str = "draft_content.json";
const DRAFT_META: &str = "draft_meta_info.json";
const ROOT_META: &str = "root_meta_info.json";

#[derive(Debug, Clone)]
struct DraftStorePaths {
    drafts_root: PathBuf,
    meta_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct InstalledDraft {
    pub path: PathBuf,
    pub name: String,
    pub warning: Option<String>,
}

/// 解压从服务端下载的剪映 ZIP；目录在离开作用域时自动清理。
pub struct ExtractedDraft {
    root: PathBuf,
    draft_dir: PathBuf,
}

impl ExtractedDraft {
    pub fn draft_dir(&self) -> &Path {
        &self.draft_dir
    }
}

impl Drop for ExtractedDraft {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub fn install_and_launch(source_draft: &Path, requested_name: &str) -> Result<String, String> {
    let store = default_draft_store()
        .ok_or_else(|| "无法确定剪映草稿目录（未找到 LOCALAPPDATA / HOME）".to_string())?;
    let installed = install_draft_at(
        source_draft,
        &store.drafts_root,
        &store.meta_dir,
        requested_name,
    )?;
    let mut message = format!(
        "剪映草稿「{}」已装入 {}",
        installed.name,
        installed.path.display()
    );
    if let Some(warning) = &installed.warning {
        message.push('；');
        message.push_str(warning);
    }
    let Some(app) = locate_jianying_app() else {
        message.push_str("；未检测到剪映程序，请手动启动剪映");
        return Ok(message);
    };
    match launch_draft(&installed.path, &app) {
        Ok(()) => {
            #[cfg(windows)]
            match activate_installed_draft(&installed.name) {
                Ok(()) => message.push_str("，并已自动打开草稿"),
                Err(error) => {
                    message.push_str("，但未能自动打开草稿：");
                    message.push_str(&error);
                }
            }
            #[cfg(not(windows))]
            message.push_str("，并已启动剪映加载草稿");
            Ok(message)
        }
        Err(error) => {
            message.push_str("；启动剪映失败：");
            message.push_str(&error);
            Ok(message)
        }
    }
}

#[cfg(windows)]
fn activate_installed_draft(draft_name: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    let helper = crate::system_files::locate_service_helper()
        .ok_or_else(|| "找不到同目录的 sdwd.exe，无法自动点开剪映草稿".to_string())?;
    let output = Command::new(&helper)
        .arg("--activate-jianying-draft")
        .arg(draft_name)
        .arg("--direct-launch")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|error| format!("调用剪映自动打开助手失败：{error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if detail.is_empty() {
        Err(format!(
            "剪映草稿自动打开助手退出码 {}",
            output.status.code().unwrap_or(-1)
        ))
    } else {
        Err(detail)
    }
}

#[cfg(test)]
pub fn install_draft(
    source_draft: &Path,
    drafts_root: &Path,
    requested_name: &str,
) -> Result<InstalledDraft, String> {
    install_draft_at(source_draft, drafts_root, drafts_root, requested_name)
}

fn install_draft_at(
    source_draft: &Path,
    drafts_root: &Path,
    meta_dir: &Path,
    requested_name: &str,
) -> Result<InstalledDraft, String> {
    let source = absolute(source_draft)?;
    if draft_document_path(&source).is_none() || !source.join(DRAFT_META).is_file() {
        return Err(
            "剪映导出目录缺少 draft_info.json（或 draft_content.json）或 draft_meta_info.json"
                .into(),
        );
    }
    std::fs::create_dir_all(drafts_root)
        .map_err(|error| format!("创建剪映草稿目录失败：{error}"))?;
    let root = absolute(drafts_root)?;
    let base_name = safe_component(requested_name);
    let (target, installed_name) = unique_target(&root, &base_name);
    let staging = root.join(format!(
        ".sdw-{}-{}-{}.tmp",
        installed_name,
        std::process::id(),
        nanos()
    ));
    let result = (|| -> Result<InstalledDraft, String> {
        std::fs::create_dir_all(&staging)
            .map_err(|error| format!("创建剪映草稿暂存目录失败：{error}"))?;
        copy_dir(&source, &staging)?;
        rewrite_draft_files(&staging, &source, &target, &root, &installed_name)?;
        std::fs::rename(&staging, &target).map_err(|error| format!("安装剪映草稿失败：{error}"))?;
        let warning = match update_root_meta(meta_dir, &root, &target, &installed_name) {
            Ok(()) => None,
            Err(error) => Some(format!("草稿索引未更新：{error}")),
        };
        Ok(InstalledDraft {
            path: target.clone(),
            name: installed_name.clone(),
            warning,
        })
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

pub fn extract_draft_zip(bytes: &[u8], key: &str) -> Result<ExtractedDraft, String> {
    let root = std::env::temp_dir().join(format!(
        "sdw-jianying-{}-{}-{}",
        safe_component(key),
        std::process::id(),
        nanos()
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("创建剪映解压目录失败：{error}"))?;
    let result = (|| -> Result<ExtractedDraft, String> {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|error| format!("解析剪映草稿 ZIP 失败：{error}"))?;
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|error| format!("读取剪映草稿 ZIP 条目失败：{error}"))?;
            let Some(relative) = entry.enclosed_name() else {
                return Err("剪映草稿 ZIP 包含非法路径".into());
            };
            let destination = root.join(relative);
            if entry.is_dir() {
                std::fs::create_dir_all(&destination)
                    .map_err(|error| format!("创建剪映草稿目录失败：{error}"))?;
            } else {
                if let Some(parent) = destination.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|error| format!("创建剪映草稿目录失败：{error}"))?;
                }
                let mut output = std::fs::File::create(&destination)
                    .map_err(|error| format!("写入剪映草稿文件失败：{error}"))?;
                std::io::copy(&mut entry, &mut output)
                    .map_err(|error| format!("解压剪映草稿失败：{error}"))?;
            }
        }
        let draft_dir =
            find_draft_dir(&root).ok_or_else(|| "剪映草稿 ZIP 里没有可用的草稿目录".to_string())?;
        Ok(ExtractedDraft {
            root: root.clone(),
            draft_dir,
        })
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&root);
    }
    result
}

pub fn launch_draft(draft_dir: &Path, app: &Path) -> Result<(), String> {
    let (program, args) = launch_command_parts(draft_dir, app);
    let mut command = Command::new(program);
    command.args(args);
    if !is_macos_app(app) {
        command.current_dir(draft_dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("{}：{error}", app.display()))
}

fn launch_command_parts(draft_dir: &Path, app: &Path) -> (PathBuf, Vec<std::ffi::OsString>) {
    if is_macos_app(app) {
        (
            PathBuf::from("open"),
            vec![
                std::ffi::OsString::from("-a"),
                app.as_os_str().to_os_string(),
                draft_dir.as_os_str().to_os_string(),
            ],
        )
    } else {
        (
            app.to_path_buf(),
            vec![draft_dir.as_os_str().to_os_string()],
        )
    }
}

pub fn locate_jianying_app() -> Option<PathBuf> {
    if let Some(path) = env_path("SDW_JIANYING_EXE")
        && path.exists()
    {
        return Some(path);
    }
    #[cfg(windows)]
    {
        let mut roots = Vec::new();
        if let Some(local) = env_path("LOCALAPPDATA") {
            roots.push(local.join("JianyingPro"));
            roots.push(local.join("ByteDance").join("JianyingPro"));
        }
        if let Some(profile) = env_path("USERPROFILE") {
            roots.push(profile.join("AppData").join("Local").join("JianyingPro"));
        }
        for key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(program_files) = env_path(key) {
                roots.push(program_files.join("JianyingPro"));
                roots.push(program_files.join("ByteDance").join("JianyingPro"));
            }
        }
        for root in roots {
            if let Some(found) = find_named_file(&root, &["JianyingPro.exe"], 5) {
                return Some(found);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let mut candidates = vec![PathBuf::from("/Applications/JianyingPro.app")];
        if let Some(home) = env_path("HOME") {
            candidates.push(home.join("Applications").join("JianyingPro.app"));
        }
        if let Some(found) = candidates.into_iter().find(|path| path.exists()) {
            return Some(found);
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut candidates = vec![
            PathBuf::from("/opt/JianyingPro/JianyingPro"),
            PathBuf::from("/usr/bin/JianyingPro"),
            PathBuf::from("/usr/local/bin/JianyingPro"),
            PathBuf::from("/usr/bin/jianying"),
            PathBuf::from("/usr/local/bin/jianying"),
        ];
        if let Some(path) = std::env::var_os("PATH") {
            for directory in std::env::split_paths(&path) {
                candidates.push(directory.join("JianyingPro"));
                candidates.push(directory.join("jianying"));
            }
        }
        if let Some(found) = candidates.into_iter().find(|path| path.is_file()) {
            return Some(found);
        }
    }
    None
}

fn default_draft_store() -> Option<DraftStorePaths> {
    if let Some(drafts_root) = env_path("SDW_JIANYING_DRAFTS_DIR") {
        return Some(DraftStorePaths {
            meta_dir: drafts_root.clone(),
            drafts_root,
        });
    }
    #[cfg(windows)]
    {
        let local = env_path("LOCALAPPDATA")
            .or_else(|| env_path("USERPROFILE").map(|home| home.join("AppData").join("Local")))?;
        let meta_dir = local
            .join("JianyingPro")
            .join("User Data")
            .join("Projects")
            .join("com.lveditor.draft");
        let drafts_root = configured_drafts_root(&meta_dir);
        return Some(DraftStorePaths {
            drafts_root,
            meta_dir,
        });
    }
    #[cfg(target_os = "macos")]
    {
        let home = env_path("HOME")?;
        let meta_dir = home
            .join("Movies")
            .join("JianyingPro")
            .join("User Data")
            .join("Projects")
            .join("com.lveditor.draft");
        let drafts_root = configured_drafts_root(&meta_dir);
        return Some(DraftStorePaths {
            drafts_root,
            meta_dir,
        });
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let base = env_path("XDG_DATA_HOME")
            .or_else(|| env_path("HOME").map(|home| home.join(".local").join("share")))?;
        let meta_dir = base
            .join("JianyingPro")
            .join("User Data")
            .join("Projects")
            .join("com.lveditor.draft");
        let drafts_root = configured_drafts_root(&meta_dir);
        return Some(DraftStorePaths {
            drafts_root,
            meta_dir,
        });
    }
    #[allow(unreachable_code)]
    None
}

fn configured_drafts_root(meta_dir: &Path) -> PathBuf {
    let index = std::fs::read(meta_dir.join(ROOT_META))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let Some(index) = index else {
        return meta_dir.to_path_buf();
    };
    let mut candidates = Vec::new();
    for key in ["draft_root_path", "root_path"] {
        if let Some(path) = index.get(key).and_then(Value::as_str) {
            candidates.push(path.to_string());
        }
    }
    if let Some(entries) = index.get("all_draft_store").and_then(Value::as_array) {
        for entry in entries {
            for key in ["draft_root_path", "root_path"] {
                if let Some(path) = entry.get(key).and_then(Value::as_str) {
                    candidates.push(path.to_string());
                }
            }
        }
    }
    candidates
        .into_iter()
        .map(|path| path.trim().to_string())
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .find(|path| path.is_dir())
        .unwrap_or_else(|| meta_dir.to_path_buf())
}

fn rewrite_draft_files(
    draft_dir: &Path,
    source_dir: &Path,
    target_dir: &Path,
    root: &Path,
    display_name: &str,
) -> Result<(), String> {
    let source_content = draft_document_path(draft_dir)
        .ok_or_else(|| "剪映草稿缺少 draft_info.json / draft_content.json".to_string())?;
    let source_content_name = source_content
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(DRAFT_INFO);
    let mut content = read_json(&source_content, source_content_name)?;
    rewrite_paths(&mut content, source_dir, target_dir, draft_dir);
    ensure_local_material_ids(&mut content);

    let meta_path = draft_dir.join(DRAFT_META);
    let mut meta = read_json(&meta_path, "draft_meta_info.json")?;
    rewrite_paths(&mut meta, source_dir, target_dir, draft_dir);
    let draft_id = content
        .get("id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            meta.get("draft_id")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
        })
        .map(str::to_string)
        .unwrap_or_else(|| Uuid::new_v4().hyphenated().to_string().to_uppercase());
    if let Some(object) = content.as_object_mut() {
        object.insert("id".into(), json!(&draft_id));
        if object
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
        {
            object.insert("name".into(), json!(display_name));
        }
    }

    for name in [DRAFT_INFO, DRAFT_CONTENT] {
        write_json(&draft_dir.join(name), &content, name)?;
    }

    let now_us = now_micros();
    let material_records = draft_material_records(&content, now_us);
    let materials_size = directory_size(draft_dir);
    let draft_json_file = preferred_draft_document(target_dir);
    let duration = content
        .get("duration")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| meta.get("tm_duration").and_then(Value::as_u64).unwrap_or(0));
    if let Some(object) = meta.as_object_mut() {
        object.insert("draft_fold_path".into(), json!(path_for_json(target_dir)));
        object.insert("draft_root_path".into(), json!(path_for_json(root)));
        object.insert("draft_name".into(), json!(display_name));
        object.insert("draft_id".into(), json!(&draft_id));
        object.insert(
            "draft_json_file".into(),
            json!(path_for_json(&draft_json_file)),
        );
        object.insert(
            "draft_timeline_materials_size".into(),
            json!(materials_size),
        );
        object.insert("streaming_edit_draft_ready".into(), json!(true));
        if object
            .get("tm_draft_create")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            == 0
        {
            object.insert("tm_draft_create".into(), json!(now_us));
        }
        object.insert("tm_draft_modified".into(), json!(now_us));
        object.insert("tm_draft_removed".into(), json!(0));
        object.insert("tm_duration".into(), json!(duration));
        object
            .entry("draft_new_version")
            .or_insert_with(|| json!(""));
        set_draft_material_pool(object, material_records);
    }
    write_json(&meta_path, &meta, DRAFT_META)
}

fn update_root_meta(
    meta_dir: &Path,
    drafts_root: &Path,
    target_dir: &Path,
    display_name: &str,
) -> Result<(), String> {
    std::fs::create_dir_all(meta_dir)
        .map_err(|error| format!("创建剪映元数据目录失败：{error}"))?;
    let index_path = meta_dir.join(ROOT_META);
    let existed = index_path.is_file();
    let mut index = if existed {
        read_json(&index_path, ROOT_META)?
    } else {
        json!({
            "all_draft_store": [],
            "draft_ids": 0,
        })
    };
    let Some(object) = index.as_object_mut() else {
        return Err("root_meta_info.json 不是对象".into());
    };
    if !existed && !object.contains_key("all_draft_store") {
        object.insert("all_draft_store".into(), json!([]));
    }
    let Some(store) = object
        .get_mut("all_draft_store")
        .and_then(Value::as_array_mut)
    else {
        return Err("root_meta_info.json 缺少 all_draft_store 数组".into());
    };
    let draft_meta = read_json(&target_dir.join(DRAFT_META), "draft_meta_info.json")?;
    let Some(meta_object) = draft_meta.as_object() else {
        return Err("draft_meta_info.json 不是对象".into());
    };
    let draft_id = meta_object
        .get("draft_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if draft_id.trim().is_empty() {
        return Err("draft_meta_info.json 缺少有效的 draft_id".into());
    }
    let now_us = now_micros();
    let cover = target_dir.join("draft_cover.jpg");
    let draft_json_file = preferred_draft_document(target_dir);
    let mut entry = draft_meta.clone();
    if let Some(entry_object) = entry.as_object_mut() {
        entry_object
            .entry("cloud_draft_cover")
            .or_insert_with(|| json!(false));
        entry_object
            .entry("cloud_draft_sync")
            .or_insert_with(|| json!(false));
        entry_object
            .entry("draft_cover")
            .or_insert_with(|| json!(""));
        entry_object
            .entry("draft_is_cloud_temp_draft")
            .or_insert_with(|| json!(false));
        entry_object
            .entry("draft_is_infinite_canvas_draft")
            .or_insert_with(|| json!(false));
        entry_object
            .entry("draft_is_pippit_draft")
            .or_insert_with(|| json!(false));
        entry_object
            .entry("draft_is_web_article_video")
            .or_insert_with(|| json!(false));
        entry_object
            .entry("draft_new_version")
            .or_insert_with(|| json!(""));
        entry_object
            .entry("draft_web_article_video_enter_from")
            .or_insert_with(|| json!(""));
        entry_object
            .entry("pippit_avatar_url")
            .or_insert_with(|| json!(""));
        entry_object
            .entry("pippit_extra_info")
            .or_insert_with(|| json!(""));
        entry_object.entry("pippit_id").or_insert_with(|| json!(""));
        entry_object
            .entry("pippit_user_name")
            .or_insert_with(|| json!(""));
        entry_object
            .entry("draft_timeline_materials_size")
            .or_insert_with(|| json!(directory_size(target_dir)));
        entry_object
            .entry("streaming_edit_draft_ready")
            .or_insert_with(|| json!(true));
        entry_object
            .entry("tm_draft_cloud_entry_id")
            .or_insert_with(|| json!(-1));
        entry_object
            .entry("tm_draft_cloud_parent_entry_id")
            .or_insert_with(|| json!(-1));
        entry_object
            .entry("tm_draft_cloud_space_id")
            .or_insert_with(|| json!(-1));
        entry_object
            .entry("tm_draft_cloud_user_id")
            .or_insert_with(|| json!(-1));
        entry_object.insert(
            "draft_cover".into(),
            json!(if cover.is_file() {
                path_for_json(&cover)
            } else {
                String::new()
            }),
        );
        entry_object.insert("draft_name".into(), json!(display_name));
        entry_object.insert("draft_fold_path".into(), json!(path_for_json(target_dir)));
        entry_object.insert(
            "draft_json_file".into(),
            json!(path_for_json(&draft_json_file)),
        );
        entry_object.insert("draft_root_path".into(), json!(path_for_json(drafts_root)));
        entry_object.insert("tm_draft_removed".into(), json!(0));
        if entry_object
            .get("tm_draft_create")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            == 0
        {
            entry_object.insert("tm_draft_create".into(), json!(now_us));
        }
        entry_object.insert("tm_draft_modified".into(), json!(now_us));
    }
    let previous_len = store.len();
    let matching = store.iter().position(|candidate| {
        candidate.get("draft_id").and_then(Value::as_str) == Some(draft_id)
            || candidate
                .get("draft_fold_path")
                .and_then(Value::as_str)
                .is_some_and(|path| same_path(path, target_dir))
    });
    let inserted = matching.is_none();
    if let Some(position) = matching {
        let mut replacement = Some(entry);
        let mut kept = Vec::with_capacity(store.len());
        for (index, candidate) in store.drain(..).enumerate() {
            if index == position {
                if let Some(entry) = replacement.take() {
                    kept.push(entry);
                }
            } else if !root_entry_matches(&candidate, draft_id, target_dir) {
                kept.push(candidate);
            }
        }
        *store = kept;
    } else {
        store.insert(0, entry);
    }
    if inserted {
        bump_draft_ids(object, previous_len, draft_id)?;
    }
    object
        .entry("draft_root_path")
        .or_insert_with(|| json!(path_for_json(drafts_root)));
    write_json(&index_path, &index, ROOT_META)?;
    Ok(())
}

fn bump_draft_ids(
    index: &mut serde_json::Map<String, Value>,
    previous_len: usize,
    draft_id: &str,
) -> Result<(), String> {
    let current = index.get("draft_ids").cloned();
    match current {
        None | Some(Value::Null) => {
            index.insert("draft_ids".into(), json!(previous_len.saturating_add(1)));
        }
        Some(Value::Number(value)) => {
            let current = value
                .as_u64()
                .ok_or_else(|| "root_meta_info.json 的 draft_ids 不是非负整数".to_string())?;
            let next = current.max(previous_len as u64).saturating_add(1);
            index.insert("draft_ids".into(), json!(next));
        }
        Some(Value::Array(mut ids)) => {
            if !ids
                .iter()
                .any(|value| value.as_str().is_some_and(|value| value == draft_id))
            {
                ids.push(json!(draft_id));
            }
            index.insert("draft_ids".into(), Value::Array(ids));
        }
        Some(_) => return Err("root_meta_info.json 的 draft_ids 类型不受支持".into()),
    }
    Ok(())
}

fn root_entry_matches(entry: &Value, draft_id: &str, target_dir: &Path) -> bool {
    entry.get("draft_id").and_then(Value::as_str) == Some(draft_id)
        || entry
            .get("draft_fold_path")
            .and_then(Value::as_str)
            .is_some_and(|path| same_path(path, target_dir))
}

fn rewrite_paths(value: &mut Value, source: &Path, target: &Path, media_source: &Path) {
    match value {
        Value::String(text) => {
            if let Some(rewritten) = rewrite_path_text(text, source, target, media_source) {
                *text = rewritten;
            }
        }
        Value::Array(items) => {
            for item in items {
                rewrite_paths(item, source, target, media_source);
            }
        }
        Value::Object(object) => {
            for item in object.values_mut() {
                rewrite_paths(item, source, target, media_source);
            }
        }
        _ => {}
    }
}

fn rewrite_path_text(
    text: &str,
    source: &Path,
    target: &Path,
    media_source: &Path,
) -> Option<String> {
    let normalized = text.replace('\\', "/");
    let source_text = path_for_json(source);
    let source_prefix = format!("{}/", source_text.trim_end_matches('/'));
    if normalized
        .to_ascii_lowercase()
        .starts_with(&source_prefix.to_ascii_lowercase())
        && normalized.len() > source_prefix.len()
    {
        let relative = &normalized[source_prefix.len()..];
        if safe_relative_path(relative) {
            return Some(format!(
                "{}/{}",
                path_for_json(target).trim_end_matches('/'),
                relative
            ));
        }
    }

    let lower = normalized.to_ascii_lowercase();
    let marker = "/media/";
    let media_relative = if lower.starts_with("media/") {
        Some(&normalized["media/".len()..])
    } else {
        lower.rfind(marker).and_then(|position| {
            let start = position + marker.len();
            normalized
                .get(start..)
                .filter(|relative| !relative.is_empty())
        })
    }?;
    if !safe_relative_path(media_relative) {
        return None;
    }
    media_source
        .join("media")
        .join(media_relative)
        .is_file()
        .then(|| path_for_json(&target.join("media").join(media_relative)))
}

fn safe_relative_path(relative: &str) -> bool {
    !relative.is_empty()
        && relative
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn ensure_local_material_ids(document: &mut Value) {
    let Some(videos) = document
        .pointer_mut("/materials/videos")
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    for (index, material) in videos.iter_mut().enumerate() {
        let Some(object) = material.as_object_mut() else {
            continue;
        };
        let current = object
            .get("local_material_id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !current.trim().is_empty() {
            continue;
        }
        let fallback = object
            .get("id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
            .or_else(|| {
                object
                    .get("path")
                    .and_then(Value::as_str)
                    .and_then(|path| Path::new(path).file_stem())
                    .and_then(|stem| stem.to_str())
                    .filter(|stem| !stem.is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| format!("sdw-video-{}", index + 1));
        object.insert("local_material_id".into(), json!(fallback));
    }
}

fn preferred_draft_document(directory: &Path) -> PathBuf {
    let order = if cfg!(target_os = "windows") {
        [DRAFT_CONTENT, DRAFT_INFO]
    } else {
        [DRAFT_INFO, DRAFT_CONTENT]
    };
    order
        .into_iter()
        .map(|name| directory.join(name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| directory.join(DRAFT_INFO))
}

fn draft_material_records(document: &Value, now_us: u64) -> Vec<Value> {
    let mut records = Vec::new();
    for (kind, is_audio) in [("videos", false), ("audios", true)] {
        let Some(materials) = document
            .pointer(&format!("/materials/{kind}"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        for material in materials {
            let Some(path) = material.get("path").and_then(Value::as_str) else {
                continue;
            };
            if path.trim().is_empty() {
                continue;
            }
            let name = material
                .get(if is_audio { "name" } else { "material_name" })
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .or_else(|| Path::new(path).file_name().and_then(|value| value.to_str()))
                .unwrap_or(path);
            let media_type = if is_audio {
                "music"
            } else {
                material
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("video")
            };
            let now_secs = now_us / 1_000_000;
            records.push(json!({
                "create_time": now_secs,
                "duration": material.get("duration").and_then(Value::as_u64).unwrap_or(0),
                "extra_info": name,
                "file_Path": path,
                "height": material.get("height").and_then(Value::as_u64).unwrap_or(0),
                "id": Uuid::new_v4().hyphenated().to_string(),
                "import_time": now_secs,
                "import_time_ms": now_us,
                "item_source": 1,
                "md5": "",
                "metetype": media_type,
                "roughcut_time_range": { "duration": -1, "start": -1 },
                "sub_time_range": { "duration": -1, "start": -1 },
                "type": 0,
                "width": material.get("width").and_then(Value::as_u64).unwrap_or(0),
            }));
        }
    }
    records
}

fn set_draft_material_pool(meta: &mut serde_json::Map<String, Value>, records: Vec<Value>) {
    let Some(groups) = meta
        .get_mut("draft_materials")
        .and_then(Value::as_array_mut)
    else {
        meta.insert(
            "draft_materials".into(),
            Value::Array(vec![json!({ "type": 0, "value": records })]),
        );
        return;
    };
    if let Some(group) = groups
        .iter_mut()
        .find(|group| group.get("type").and_then(Value::as_u64) == Some(0))
    {
        group["value"] = Value::Array(records);
    } else {
        groups.insert(0, json!({ "type": 0, "value": records }));
    }
}

fn read_json(path: &Path, name: &str) -> Result<Value, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("读取 {name} 失败：{error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("解析 {name} 失败：{error}"))
}

fn write_json(path: &Path, value: &Value, name: &str) -> Result<(), String> {
    let bytes =
        serde_json::to_vec_pretty(value).map_err(|error| format!("序列化 {name} 失败：{error}"))?;
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or(name);
    let temp = path.with_file_name(format!(".{file_name}.{}.tmp", Uuid::new_v4().simple()));
    std::fs::write(&temp, &bytes).map_err(|error| format!("写入 {name} 暂存文件失败：{error}"))?;
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        std::fs::write(path, bytes)
            .map_err(|fallback| format!("替换 {name} 失败：{error}；直接写入失败：{fallback}"))?;
    }
    Ok(())
}

fn copy_dir(source: &Path, target: &Path) -> Result<(), String> {
    for entry in std::fs::read_dir(source)
        .map_err(|error| format!("读取草稿目录 {} 失败：{error}", source.display()))?
    {
        let entry = entry.map_err(|error| format!("读取草稿目录项失败：{error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("读取草稿目录项类型失败：{error}"))?;
        if file_type.is_symlink() {
            return Err(format!(
                "剪映草稿不允许包含符号链接：{}",
                entry.path().display()
            ));
        }
        let destination = target.join(entry.file_name());
        if file_type.is_dir() {
            std::fs::create_dir_all(&destination)
                .map_err(|error| format!("创建草稿子目录失败：{error}"))?;
            copy_dir(&entry.path(), &destination)?;
        } else if file_type.is_file() {
            std::fs::copy(entry.path(), &destination)
                .map_err(|error| format!("复制草稿文件失败：{error}"))?;
        }
    }
    Ok(())
}

fn find_draft_dir(root: &Path) -> Option<PathBuf> {
    let mut directories = vec![(root.to_path_buf(), 0usize)];
    while let Some((directory, depth)) = directories.pop() {
        if draft_document_path(&directory).is_some() && directory.join(DRAFT_META).is_file() {
            return Some(directory);
        }
        if depth >= 5 {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        let mut children: Vec<_> = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.path())
            .collect();
        children.sort();
        for child in children.into_iter().rev() {
            directories.push((child, depth + 1));
        }
    }
    None
}

fn draft_document_path(directory: &Path) -> Option<PathBuf> {
    [DRAFT_INFO, DRAFT_CONTENT]
        .into_iter()
        .map(|name| directory.join(name))
        .find(|path| path.is_file())
}

fn unique_target(root: &Path, base: &str) -> (PathBuf, String) {
    let first = root.join(base);
    if !first.exists() {
        return (first, base.to_string());
    }
    for index in 2..10_000 {
        let name = format!("{base}_{index}");
        let candidate = root.join(&name);
        if !candidate.exists() {
            return (candidate, name);
        }
    }
    let fallback = format!("{base}_{}", now_micros());
    (root.join(&fallback), fallback)
}

fn safe_component(value: &str) -> String {
    let mut output = String::new();
    for ch in value.trim().chars() {
        if ch.is_alphanumeric() || matches!(ch, '-' | '_') {
            output.push(ch);
        } else if !output.ends_with('_') {
            output.push('_');
        }
        if output.chars().count() >= 80 {
            break;
        }
    }
    let output = output.trim_matches('_');
    if output.is_empty() {
        "SDWorkflow_Draft".into()
    } else {
        output.to_string()
    }
}

fn absolute(path: &Path) -> Result<PathBuf, String> {
    std::path::absolute(path).map_err(|error| format!("解析路径 {} 失败：{error}", path.display()))
}

fn same_path(candidate: &str, expected: &Path) -> bool {
    let candidate = Path::new(candidate);
    absolute(candidate).is_ok_and(|path| path == expected)
}

fn path_for_json(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn directory_size(path: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                total = total.saturating_add(entry.metadata().map(|meta| meta.len()).unwrap_or(0));
            }
        }
    }
    total
}

#[cfg(windows)]
fn find_named_file(root: &Path, names: &[&str], max_depth: usize) -> Option<PathBuf> {
    if !root.is_dir() {
        return None;
    }
    let mut directories = vec![(root.to_path_buf(), 0usize)];
    while let Some((directory, depth)) = directories.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        let mut children = Vec::new();
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_file()
                && names.iter().any(|name| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case(name)
                })
            {
                return Some(entry.path());
            }
            if kind.is_dir() && depth < max_depth {
                children.push(entry.path());
            }
        }
        children.sort();
        for child in children.into_iter().rev() {
            directories.push((child, depth + 1));
        }
    }
    None
}

fn is_macos_app(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("app"))
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0)
}

fn now_micros() -> u64 {
    (nanos() / 1_000).min(u64::MAX as u128) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "sdw-jianying-test-{name}-{}-{}",
            std::process::id(),
            nanos()
        ));
        std::fs::create_dir_all(&root).expect("temp root");
        root
    }

    fn write_source_draft(root: &Path) -> PathBuf {
        let draft = root.join("Demo_12345678");
        std::fs::create_dir_all(draft.join("media")).expect("media dir");
        std::fs::write(draft.join("media").join("shot.mp4"), b"video").expect("media");
        std::fs::write(
            draft.join(DRAFT_CONTENT),
            serde_json::to_vec(&json!({
                "materials": {
                    "videos": [{
                        "path": draft.join("media").join("shot.mp4").to_string_lossy()
                    }]
                }
            }))
            .unwrap(),
        )
        .expect("content");
        std::fs::write(
            draft.join(DRAFT_META),
            serde_json::to_vec(&json!({
                "draft_name": "Demo_12345678",
                "draft_id": "DRAFT-ID",
                "draft_fold_path": draft.to_string_lossy(),
                "draft_root_path": root.to_string_lossy(),
                "tm_draft_create": 0
            }))
            .unwrap(),
        )
        .expect("meta");
        draft
    }

    #[test]
    fn installs_rewrites_media_paths_and_never_overwrites_existing_draft() {
        let root = temp_root("install");
        let source = write_source_draft(&root.join("export"));
        let drafts_root = root.join("drafts");
        std::fs::create_dir_all(&drafts_root).unwrap();
        std::fs::write(
            drafts_root.join(ROOT_META),
            serde_json::to_vec(&json!({
                "all_draft_store": [],
                "draft_root_path": drafts_root.to_string_lossy()
            }))
            .unwrap(),
        )
        .unwrap();

        let first = install_draft(&source, &drafts_root, "Demo_12345678").unwrap();
        assert_eq!(first.name, "Demo_12345678");
        assert!(first.path.join("media").join("shot.mp4").is_file());
        assert!(first.warning.is_none());
        let content: Value =
            serde_json::from_slice(&std::fs::read(first.path.join(DRAFT_CONTENT)).unwrap())
                .unwrap();
        let draft_info: Value =
            serde_json::from_slice(&std::fs::read(first.path.join(DRAFT_INFO)).unwrap()).unwrap();
        assert_eq!(draft_info["id"], "DRAFT-ID");
        assert_eq!(content["id"], draft_info["id"]);
        assert!(
            !content["materials"]["videos"][0]["local_material_id"]
                .as_str()
                .unwrap_or("")
                .is_empty()
        );
        let media_path = content["materials"]["videos"][0]["path"]
            .as_str()
            .expect("rewritten media path");
        assert!(
            Path::new(media_path).starts_with(&first.path),
            "media path should point into installed draft: {media_path}"
        );
        assert!(Path::new(media_path).is_file());
        let meta: Value =
            serde_json::from_slice(&std::fs::read(first.path.join(DRAFT_META)).unwrap()).unwrap();
        let expected_fold_path = path_for_json(&first.path);
        assert_eq!(
            meta["draft_fold_path"].as_str(),
            Some(expected_fold_path.as_str())
        );
        let media_pool = meta["draft_materials"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["type"] == 0)
            .and_then(|group| group["value"].as_array())
            .unwrap();
        assert_eq!(media_pool.len(), 1);
        assert_eq!(media_pool[0]["file_Path"], media_path);
        assert_eq!(media_pool[0]["metetype"], "video");
        let index: Value =
            serde_json::from_slice(&std::fs::read(drafts_root.join(ROOT_META)).unwrap()).unwrap();
        let entries = index["all_draft_store"].as_array().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["draft_id"], "DRAFT-ID");
        assert_eq!(index["draft_ids"], 1);
        assert!(
            entries[0]["draft_json_file"]
                .as_str()
                .is_some_and(|path| Path::new(path).is_file())
        );
        assert!(entries[0]["tm_draft_create"].as_u64().unwrap() > 0);
        assert!(
            entries[0]["draft_timeline_materials_size"]
                .as_u64()
                .unwrap()
                > 0
        );

        let second = install_draft(&source, &drafts_root, "Demo_12345678").unwrap();
        assert_eq!(second.name, "Demo_12345678_2");
        assert!(first.path.is_dir());
        assert!(second.path.is_dir());
        let index: Value =
            serde_json::from_slice(&std::fs::read(drafts_root.join(ROOT_META)).unwrap()).unwrap();
        assert_eq!(index["all_draft_store"].as_array().unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn installs_new_layout_draft_and_creates_missing_root_index() {
        let root = temp_root("new-layout");
        let source = root.join("export").join("Demo_NEW");
        std::fs::create_dir_all(source.join("media")).unwrap();
        std::fs::write(source.join("media").join("shot.mp4"), b"video").unwrap();
        std::fs::write(
            source.join(DRAFT_INFO),
            serde_json::to_vec_pretty(&json!({
                "id": "NEW-DRAFT-ID",
                "name": "Demo_NEW",
                "duration": 1200000,
                "materials": {
                    "videos": [{
                        "id": "VIDEO-MATERIAL",
                        "local_material_id": "",
                        "path": "/old/server/exports/Demo_NEW/media/shot.mp4"
                    }]
                }
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            source.join(DRAFT_META),
            serde_json::to_vec_pretty(&json!({
                "draft_name": "Demo_NEW",
                "draft_id": "NEW-DRAFT-ID",
                "draft_fold_path": source.to_string_lossy(),
                "tm_draft_create": 0
            }))
            .unwrap(),
        )
        .unwrap();
        let drafts_root = root.join("drafts");

        let installed = install_draft(&source, &drafts_root, "Demo_NEW").unwrap();
        assert!(installed.warning.is_none());
        assert!(installed.path.join(DRAFT_INFO).is_file());
        assert!(installed.path.join(DRAFT_CONTENT).is_file());
        let info: Value =
            serde_json::from_slice(&std::fs::read(installed.path.join(DRAFT_INFO)).unwrap())
                .unwrap();
        assert_eq!(info["id"], "NEW-DRAFT-ID");
        assert_eq!(
            info["materials"]["videos"][0]["local_material_id"],
            "VIDEO-MATERIAL"
        );
        let rewritten = info["materials"]["videos"][0]["path"]
            .as_str()
            .expect("rewritten path");
        assert!(Path::new(rewritten).starts_with(&installed.path));
        assert!(Path::new(rewritten).is_file());

        let index_path = drafts_root.join(ROOT_META);
        let index: Value = serde_json::from_slice(&std::fs::read(&index_path).unwrap()).unwrap();
        assert_eq!(index["draft_ids"], 1);
        let entry = &index["all_draft_store"][0];
        assert_eq!(entry["draft_id"], "NEW-DRAFT-ID");
        assert_eq!(entry["streaming_edit_draft_ready"], true);
        assert_eq!(
            entry["draft_json_file"].as_str(),
            Some(path_for_json(&preferred_draft_document(&installed.path)).as_str())
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn uses_configured_draft_root_while_updating_the_real_meta_directory() {
        let root = temp_root("configured-root");
        let meta_dir = root.join("meta");
        let drafts_root = root.join("custom-drafts");
        std::fs::create_dir_all(&meta_dir).unwrap();
        std::fs::create_dir_all(&drafts_root).unwrap();
        std::fs::write(
            meta_dir.join(ROOT_META),
            serde_json::to_vec(&json!({
                "all_draft_store": [{
                    "draft_id": "EXISTING",
                    "draft_name": "Existing",
                    "draft_root_path": drafts_root.to_string_lossy(),
                }]
            }))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(configured_drafts_root(&meta_dir), drafts_root);

        let source = write_source_draft(&root.join("export"));
        let installed =
            install_draft_at(&source, &drafts_root, &meta_dir, "ConfiguredDraft").unwrap();
        assert!(installed.path.starts_with(&drafts_root));
        assert_eq!(installed.path.file_name().unwrap(), "ConfiguredDraft");
        assert!(!meta_dir.join("ConfiguredDraft").exists());

        let index: Value =
            serde_json::from_slice(&std::fs::read(meta_dir.join(ROOT_META)).unwrap()).unwrap();
        let entries = index["all_draft_store"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["draft_name"], "ConfiguredDraft");
        assert_eq!(entries[0]["draft_root_path"], path_for_json(&drafts_root));
        assert_eq!(entries[1]["draft_id"], "EXISTING");

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn extracts_and_installs_zip_with_only_draft_info() {
        use std::io::Write as _;

        let root = temp_root("extract-new-layout");
        let mut bytes = Vec::new();
        {
            let mut archive = zip::ZipWriter::new(Cursor::new(&mut bytes));
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for (name, content) in [
                (
                    "Demo_ZIP/draft_info.json",
                    br#"{
                        "id": "ZIP-DRAFT-ID",
                        "name": "Demo_ZIP",
                        "duration": 800000,
                        "materials": {
                            "videos": [{
                                "id": "ZIP-VIDEO-ID",
                                "local_material_id": "ZIP-VIDEO-ID",
                                "path": "media/shot.mp4"
                            }]
                        }
                    }"#
                    .as_slice(),
                ),
                (
                    "Demo_ZIP/draft_meta_info.json",
                    br#"{
                        "draft_id": "ZIP-DRAFT-ID",
                        "draft_name": "Demo_ZIP",
                        "tm_draft_create": 0
                    }"#
                    .as_slice(),
                ),
                ("Demo_ZIP/media/shot.mp4", b"video".as_slice()),
            ] {
                archive.start_file(name, options).unwrap();
                archive.write_all(content).unwrap();
            }
            archive.finish().unwrap();
        }

        let extracted = extract_draft_zip(&bytes, "new-layout").unwrap();
        let drafts_root = root.join("drafts");
        let installed = install_draft(extracted.draft_dir(), &drafts_root, "Demo_ZIP").unwrap();
        assert!(installed.path.join(DRAFT_INFO).is_file());
        assert!(installed.path.join(DRAFT_CONTENT).is_file());
        let info: Value =
            serde_json::from_slice(&std::fs::read(installed.path.join(DRAFT_INFO)).unwrap())
                .unwrap();
        assert_eq!(info["id"], "ZIP-DRAFT-ID");
        let media_path = info["materials"]["videos"][0]["path"].as_str().unwrap();
        assert!(Path::new(media_path).starts_with(&installed.path));
        assert!(Path::new(media_path).is_file());

        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn launch_passes_the_installed_draft_directory_to_the_app() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_root("launch");
        let draft = root.join("Draft_1");
        std::fs::create_dir_all(&draft).unwrap();
        let log = root.join("opened.txt");
        let launcher = root.join("fake-jianying.sh");
        std::fs::write(
            &launcher,
            format!(
                "#!/bin/sh\nprintf '%s' \"$1\" > '{}'\n",
                log.to_string_lossy().replace('\'', "'\"'\"'")
            ),
        )
        .unwrap();
        let mut permissions = std::fs::metadata(&launcher).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&launcher, permissions).unwrap();

        launch_draft(&draft, &launcher).expect("launch fake app");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !log.is_file() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(
            std::fs::read_to_string(&log).expect("open log"),
            draft.to_string_lossy()
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn launch_command_uses_the_draft_path_as_a_startup_argument() {
        let draft = Path::new(r"C:\Drafts\SDWorkflow_Demo");
        let app = Path::new(r"C:\JianyingPro\JianyingPro.exe");
        let (program, args) = launch_command_parts(draft, app);
        assert_eq!(program, app);
        assert_eq!(
            args.last().and_then(|value| value.to_str()),
            Some(r"C:\Drafts\SDWorkflow_Demo")
        );
    }
}
