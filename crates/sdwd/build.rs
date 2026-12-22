//! 给 Windows exe 挂上应用图标（资源管理器/快捷方式/任务栏显示的就是它）。
//!
//! v2 不把前端/配置嵌进 exe（从 exe 同目录读 `ui/dist` 和 `config`），这里只做图标。
//! 非 Windows 目标直接跳过，Linux 构建不需要 windres。

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

/// 版本号里的打包时间戳：UTC `YYYYMMDDHHMMSS`。
fn utc_stamp(epoch_secs: u64) -> String {
    let days = (epoch_secs / 86_400) as i64;
    let secs = epoch_secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}{:02}{:02}{:02}",
        secs / 3600,
        (secs / 60) % 60,
        secs % 60
    )
}

/// Howard Hinnant 的 civil_from_days（1970-01-01 起的天数 → 年月日）。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (year + i64::from(month <= 2), month, day)
}

fn utc_stamp_to_iso(stamp: &str) -> String {
    if stamp.len() != 14 || !stamp.bytes().all(|byte| byte.is_ascii_digit()) {
        return String::new();
    }
    format!(
        "{}-{}-{}T{}:{}:{}Z",
        &stamp[0..4],
        &stamp[4..6],
        &stamp[6..8],
        &stamp[8..10],
        &stamp[10..12],
        &stamp[12..14]
    )
}

/// `2.0.0-alpha.1+sdworkflow.<打包时间哈希>`。
///
/// 打包脚本会先把同一个 `SDW_VERSION` 导出给 cargo 和 NSIS，保证 exe 自报版本
/// 与安装包文件名/清单版本一致；普通 `cargo build` 则按本次编译时间生成。
fn embed_version() {
    println!("cargo:rerun-if-env-changed=SDW_VERSION");
    println!("cargo:rerun-if-env-changed=SDW_BUILD_STAMP");
    let base = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let stamp = std::env::var("SDW_BUILD_STAMP")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|value| value.as_secs())
                .unwrap_or_default();
            utc_stamp(now)
        });
    let version = match std::env::var("SDW_VERSION")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    {
        Some(version) => version,
        None => {
            let digest = Sha256::digest(format!("SDWorkflow {stamp}").as_bytes());
            let hash = digest
                .iter()
                .take(4)
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            format!("{base}+sdworkflow.{hash}")
        }
    };
    println!("cargo:rustc-env=SDW_BUILD_STAMP={stamp}");
    println!("cargo:rustc-env=SDW_BUILD_AT={}", utc_stamp_to_iso(&stamp));
    println!("cargo:rustc-env=SDW_VERSION={version}");
}

fn embed_icon() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico = manifest.join("../../scripts/windows/app.ico");
    let ico = ico.canonicalize().unwrap_or(ico);
    if !ico.is_file() {
        println!("cargo:warning=scripts/windows/app.ico 不存在，exe 没有图标");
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
    println!("cargo:warning=没有找到 windres，exe 图标会缺失（安装包图标不受影响）");
}

fn main() {
    embed_icon();
    embed_version();
}
