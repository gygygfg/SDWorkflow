//! 给 Windows 原生入口 `SDWorkflow.exe` 嵌入 app.ico（资源管理器/快捷方式图标）。
//! 非 Windows 目标直接跳过。

use std::fs;
use std::path::PathBuf;

fn embed_version() {
    println!("cargo:rerun-if-env-changed=SDW_VERSION");
    let version = std::env::var("SDW_VERSION")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    println!("cargo:rustc-env=SDW_APP_VERSION={version}");
}

fn embed_icon() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico = manifest.join("../../scripts/windows/app.ico");
    let ico = ico.canonicalize().unwrap_or(ico);
    if !ico.is_file() {
        println!("cargo:warning=scripts/windows/app.ico 不存在，原生入口 exe 没有图标");
        return;
    }
    println!("cargo:rerun-if-changed={}", ico.display());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let rc = out.join("app.rc");
    fs::write(&rc, format!("1 ICON \"{}\"\n", ico.display())).unwrap();

    let target = std::env::var("TARGET").unwrap_or_default();
    let tools: &[&str] = if target.contains("windows-gnu") {
        &["x86_64-w64-mingw32-windres", "windres"]
    } else {
        &["llvm-windres", "windres"]
    };
    let res = out.join("app.res");
    for tool in tools {
        let ok = std::process::Command::new(tool)
            .args(["-O", "coff", "-o"])
            .arg(&res)
            .arg(&rc)
            .status()
            .map(|st| st.success())
            .unwrap_or(false);
        if ok && res.is_file() {
            println!("cargo:rustc-link-arg-bins={}", res.display());
            return;
        }
    }
    println!("cargo:warning=没有找到 windres，原生入口 exe 图标会缺失");
}

fn main() {
    embed_version();
    embed_icon();
}
