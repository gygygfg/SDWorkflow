//! 预算配置与 ComfyUI 工作流目录补测：环境变量指向自定义目录/文件。

use std::path::PathBuf;

use sdw_adapters::budget::load_budget;
use sdw_adapters::comfy_workflows;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sdw-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn load_budget_reads_custom_file_line_46() {
    let dir = temp_dir("budget");
    let path = dir.join("budget.yaml");
    std::fs::write(&path, "monthly_cap_cny: 55\nper_job_max_cny: 7.5\n").unwrap();
    std::env::set_var("SDW_BUDGET", &path);
    let policy = load_budget();
    std::env::remove_var("SDW_BUDGET");
    assert_eq!(policy.monthly_cap_cny, 55.0);
    assert_eq!(policy.per_job_max_cny, 7.5);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn comfy_workflows_list_and_get_from_custom_dir() {
    let dir = temp_dir("workflows");
    std::fs::write(dir.join("a.json"), r#"{"1":{"inputs":{}}}"#).unwrap();
    std::fs::write(dir.join("ignored.txt"), "x").unwrap();
    std::fs::write(dir.join("bad.json"), "not json").unwrap();
    std::fs::write(dir.join("arr.json"), "[1,2,3]").unwrap();
    std::env::set_var("SDW_COMFY_WORKFLOWS", &dir);

    let listed = comfy_workflows::list();
    let a = listed
        .iter()
        .find(|item| item.id == "a")
        .expect("a.json 应出现在列表中");
    assert_eq!(a.source, "file");
    assert_eq!(a.size_bytes, r#"{"1":{"inputs":{}}}"#.len());
    assert!(listed
        .iter()
        .any(|item| item.id == "bad" && item.source == "file"));
    assert!(listed
        .iter()
        .any(|item| item.id == "arr" && item.source == "file"));
    // 没有目录覆盖的内置项仍然兜底。
    assert!(listed
        .iter()
        .any(|item| item.id == "sd15_t2i" && item.source == "embedded"));

    let (value, source) = comfy_workflows::get("a").unwrap();
    assert_eq!(source, "file");
    assert!(value.is_object());
    assert!(value.get("1").is_some());

    // 目录文件不是合法 JSON。
    let err = comfy_workflows::get("bad").unwrap_err();
    assert!(err.contains("不是 JSON"), "{err}");

    // 目录文件是 JSON 但不是对象。
    let err = comfy_workflows::get("arr").unwrap_err();
    assert!(err.contains("必须是 JSON 对象"), "{err}");

    // 不在目录内的 id 回退到内置工作流。
    let (_, source) = comfy_workflows::get("sd15_t2i").unwrap();
    assert_eq!(source, "embedded");

    std::env::remove_var("SDW_COMFY_WORKFLOWS");
    let _ = std::fs::remove_dir_all(dir);
}
