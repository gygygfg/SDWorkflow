//! sdwd：SDWorkflow v2 守护进程 / 自检 CLI。
//!
//! Windows release 按 GUI 程序链接：双击/快捷方式启动时系统不分配控制台，
//! 不会闪黑框。CLI 子命令（`models` / `update` / `sources` …）启动时再挂到
//! 调用方终端上，输出照常可见。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::io::Read;
use std::net::SocketAddr;
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sdw_adapters::{EventBus, FfmpegComposer, LocalPackWriter, ThumbnailCache};
use sdw_app::worker::WorkerOutcome;
use sdw_store::Db;

/// `sdwd style-assets [status]` / `install <id>` / `generate [id ...]`。
fn run_style_assets(args: &[String]) -> anyhow::Result<()> {
    let catalog = sdwd::bootstrap::load_style_catalog();
    let home = std::env::var("SDW_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(".sdw"));
    let root = sdw_app::style_assets::root(&home);
    match args.get(2).map(String::as_str) {
        None | Some("status") => {
            let packs: Vec<serde_json::Value> = catalog
                .assets()
                .packs
                .iter()
                .map(|pack| {
                    serde_json::json!({
                        "id": pack.id,
                        "label": pack.label,
                        "url": pack.url,
                        "bytes": pack.bytes,
                        "sha256": pack.sha256,
                        "install_dir": pack.install_dir,
                        "installed": sdw_app::style_assets::installed(&home, pack),
                        "ready": sdw_app::style_assets::ready(&home, pack),
                        "image_count": sdw_app::style_assets::image_count(&home, pack),
                    })
                })
                .collect();
            let generated = catalog
                .styles()
                .iter()
                .filter(|style| {
                    sdw_app::style_assets::generated_frame_path(&home, &style.id).is_some()
                })
                .count();
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "enabled": catalog.assets().enabled,
                    "root": root.to_string_lossy(),
                    "generated": {
                        "count": generated,
                        "dir": root.join(sdw_app::style_assets::GENERATED_DIR).to_string_lossy(),
                    },
                    "packs": packs,
                }))?
            );
            Ok(())
        }
        Some("install") => {
            let id = args.get(3).ok_or_else(|| {
                anyhow::anyhow!("用法: sdwd style-assets install <id> [--file 本地包]")
            })?;
            let pack = catalog
                .pack(id)
                .ok_or_else(|| anyhow::anyhow!("参考包 {id} 不存在"))?
                .clone();
            let file = args
                .iter()
                .position(|arg| arg == "--file")
                .and_then(|index| args.get(index + 1));
            let target = if let Some(file) = file {
                let bytes = std::fs::read(file)
                    .map_err(|error| anyhow::anyhow!("读取 {file} 失败: {error}"))?;
                sdw_adapters::style_pack::install_bytes(&pack, &root, &bytes)
            } else {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(sdw_adapters::style_pack::install(&pack, &root))
            }
            .map_err(|error| anyhow::anyhow!(error))?;
            println!("installed: {}", target.display());
            Ok(())
        }
        Some("generate") => run_style_assets_generate(args, &catalog, &home),
        Some(other) => {
            anyhow::bail!("未知 style-assets 子命令：{other}（status | install | generate）")
        }
    }
}

fn run_style_assets_generate(
    args: &[String],
    catalog: &sdw_app::styles::StyleCatalog,
    home: &std::path::Path,
) -> anyhow::Result<()> {
    use futures_util::stream::{self, StreamExt};
    use sdw_adapters::ark::ArkGateway;
    use sdw_adapters::provider_catalog::find_provider;
    use sdw_app::ports::ModelRoute;

    let ark = find_provider("ark").ok_or_else(|| anyhow::anyhow!("缺少火山方舟供应商定义"))?;
    let default_model = ark
        .default_models
        .iter()
        .find(|item| item.model_type == "image")
        .map(|item| item.id)
        .ok_or_else(|| anyhow::anyhow!("火山方舟没有默认图片模型"))?;
    let mut model = std::env::var("SDW_STYLE_IMAGE_MODEL")
        .or_else(|_| std::env::var("ARK_IMAGE_MODEL"))
        .unwrap_or_else(|_| default_model.to_string());
    let mut size: Option<String> = None;
    let mut parallel = 3usize;
    let mut force = false;
    let mut ids = Vec::new();
    let mut index = 3;
    while index < args.len() {
        match args[index].as_str() {
            "--model" => {
                model = args
                    .get(index + 1)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("--model 缺参数"))?;
                index += 2;
            }
            "--size" => {
                size = Some(
                    args.get(index + 1)
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!("--size 缺参数"))?,
                );
                index += 2;
            }
            "--parallel" => {
                parallel = args
                    .get(index + 1)
                    .ok_or_else(|| anyhow::anyhow!("--parallel 缺参数"))?
                    .parse::<usize>()
                    .map_err(|_| anyhow::anyhow!("--parallel 必须是 1-6 的整数"))?
                    .clamp(1, 6);
                index += 2;
            }
            "--force" => {
                force = true;
                index += 1;
            }
            flag if flag.starts_with('-') => {
                anyhow::bail!("未知 style-assets generate 参数：{flag}")
            }
            id => {
                ids.push(id.to_string());
                index += 1;
            }
        }
    }

    let key_env = std::iter::once(ark.key_env)
        .chain(ark.fallback_key_envs.iter().copied())
        .find(|name| {
            std::env::var(name)
                .map(|value| !value.trim().is_empty())
                .unwrap_or(false)
        })
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("未设置 ARK_API_KEY / DOUBAO_API_KEY，无法调用火山方舟"))?;
    let base_url = std::env::var("ARK_BASE_URL").unwrap_or_else(|_| ark.base_url.to_string());

    let selected = if ids.is_empty() {
        catalog.styles().to_vec()
    } else {
        let mut cards = Vec::with_capacity(ids.len());
        for id in ids {
            cards.push(
                catalog
                    .get(&id)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("风格卡 {id} 不存在"))?,
            );
        }
        cards
    };
    let mut seen = std::collections::HashSet::new();
    let pending: Vec<_> = selected
        .into_iter()
        .filter(|card| seen.insert(card.id.clone()))
        .filter(|card| {
            force || sdw_app::style_assets::generated_frame_path(home, &card.id).is_none()
        })
        .collect();
    if pending.is_empty() {
        println!("所有选中的风格卡都已有火山方舟参考图；需要重生成请加 --force。");
        return Ok(());
    }

    println!(
        "调用火山方舟生成 {} 张风格参考图：模型 {model}，并发 {parallel}",
        pending.len()
    );
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let gateway = Arc::new(ArkGateway::new());
    let failed = runtime.block_on(async {
        let mut stream = stream::iter(pending.into_iter().map(|card| {
            let gateway = gateway.clone();
            let base_url = base_url.clone();
            let key_env = key_env.clone();
            let model = model.clone();
            let size = size.clone();
            async move {
                let route = ModelRoute {
                    provider: "ark".into(),
                    base_url,
                    model,
                    api_key_env: Some(key_env),
                    timeout_secs: 240,
                    options: serde_json::json!({}),
                };
                let requested_size = size
                    .as_deref()
                    .unwrap_or_else(|| sdw_app::style_assets::frame_size(&card));
                let prompt = sdw_app::style_assets::frame_prompt(&card);
                let result = gateway
                    .generate_image(&route, &prompt, requested_size)
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|media| {
                        sdw_app::style_assets::save_generated_frame(
                            home,
                            &card.id,
                            &media.mime,
                            &media.bytes,
                        )
                    });
                (card.id, result)
            }
        }))
        .buffer_unordered(parallel);
        let mut failed = 0usize;
        while let Some((id, result)) = stream.next().await {
            match result {
                Ok(path) => println!("  {id}: {}", path.display()),
                Err(error) => {
                    failed += 1;
                    eprintln!("  {id}: 失败 - {error}");
                }
            }
        }
        failed
    });
    if failed > 0 {
        anyhow::bail!("{failed} 张风格参考图生成失败");
    }
    Ok(())
}

/// `sdwd sources list` / `sdwd sources bench [--query 词] [--samples N]`。
fn run_sources(args: &[String]) -> anyhow::Result<()> {
    match args.get(2).map(String::as_str) {
        Some("list") => {
            let catalog = sdwd::bootstrap::load_source_catalog();
            for site in catalog.sites() {
                println!(
                    "{:<12} {:<24} {:<22} {:<8} {}",
                    site.id,
                    site.name,
                    site.kinds.join("/"),
                    site.access,
                    if site.unverified {
                        "unverified"
                    } else {
                        "verified"
                    }
                );
            }
            Ok(())
        }
        Some("bench") => {
            let mut query = "nature".to_string();
            let mut samples = 2usize;
            let mut index = 3;
            while index < args.len() {
                match args[index].as_str() {
                    "--query" => {
                        query = args
                            .get(index + 1)
                            .cloned()
                            .ok_or_else(|| anyhow::anyhow!("--query 缺参数"))?;
                        index += 2;
                    }
                    "--samples" => {
                        samples = args
                            .get(index + 1)
                            .and_then(|value| value.parse().ok())
                            .ok_or_else(|| anyhow::anyhow!("--samples 需要数字"))?;
                        index += 2;
                    }
                    other => anyhow::bail!("未知参数: {other}"),
                }
            }
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            runtime.block_on(sdwd::sources_bench::run(&query, samples))
        }
        _ => {
            eprintln!("用法：sdwd sources list | sdwd sources bench [--query 词] [--samples N]");
            std::process::exit(2);
        }
    }
}

/// `sdwd models list|status|plan|install|verify`：本地模型清单、下载安装与体检。
fn run_models(args: &[String]) -> anyhow::Result<()> {
    use sdw_app::models::{self, InstallRequest, ModelService};

    let home = std::env::var_os("SDW_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".sdw"));
    let lock_path = std::env::var_os("SDW_MODELS_LOCK")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("config/models.lock.yaml"));
    let manifest = models::load_manifest(&lock_path)
        .map_err(|error| anyhow::anyhow!("模型清单不可用（{}）：{error}", lock_path.display()))?;
    let root = sdwd::bootstrap::models_root(&home);
    let mirror = match std::env::var("SDW_MODEL_MIRROR") {
        Ok(value) => sdw_domain::models::Mirror::parse(&value)
            .ok_or_else(|| anyhow::anyhow!("SDW_MODEL_MIRROR 只支持 modelscope|hf：{value}"))?,
        Err(_) => sdw_domain::models::Mirror::default(),
    };
    let mut service = ModelService::new(manifest, root);

    let sub = args.get(2).map(String::as_str).unwrap_or("list");
    match sub {
        "list" => {
            let preset = arg_value(args, "--preset");
            let items = service
                .list(preset.as_deref())
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
            println!(
                "{:<28} {:<34} {:>10}  {:<8} {}",
                "ID", "TITLE", "SIZE", "STATE", "TARGET"
            );
            for item in &items {
                println!(
                    "{:<28} {:<34} {:>10}  {:<8} {}",
                    item.id,
                    item.title.chars().take(18).collect::<String>(),
                    human_bytes(item.size_bytes),
                    item.state,
                    item.target
                );
            }
            println!(
                "\n{} 项 · 模型根目录 {}",
                items.len(),
                service.root().display()
            );
            Ok(())
        }
        "status" => {
            let status = service
                .status()
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
            println!("{}", serde_json::to_string_pretty(&status)?);
            if status
                .items
                .iter()
                .any(|item| item.installed && !item.verified)
            {
                std::process::exit(1);
            }
            Ok(())
        }
        "plan" => {
            let preset = arg_value(args, "--preset").unwrap_or_else(|| "all".into());
            let plan = service
                .plan(&preset)
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
            println!("{}", serde_json::to_string_pretty(&plan)?);
            Ok(())
        }
        "verify" => {
            let id = arg_value(args, "--id");
            let report = service
                .verify(id.as_deref())
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            if report
                .items
                .iter()
                .any(|item| item.installed && !item.verified)
            {
                std::process::exit(1);
            }
            Ok(())
        }
        "install" => {
            let preset = arg_value(args, "--preset").unwrap_or_else(|| "all".into());
            let ids = values(args, "--id");
            let file = arg_value(args, "--file").map(PathBuf::from);
            service = service
                .with_mirror(mirror)
                .with_fetcher(std::sync::Arc::new(sdw_adapters::HttpModelFetcher::new()));
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            let report = runtime.block_on(service.install(InstallRequest { preset, ids, file }))?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            if !report.ok() {
                std::process::exit(1);
            }
            Ok(())
        }
        other => {
            eprintln!(
                "用法：sdwd models list [--preset <name>] | status | plan --preset <name> | \
                 install (--id <id>... | --preset <name>) [--file <本地路径>] | verify [--id <id>]"
            );
            anyhow::bail!("未知 models 子命令：{other}");
        }
    }
}

fn arg_value(args: &[String], name: &str) -> Option<String> {
    let index = args.iter().position(|value| value == name)?;
    args.get(index + 1).cloned()
}

fn values(args: &[String], name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == name {
            if let Some(value) = args.get(index + 1) {
                out.push(value.clone());
                index += 2;
                continue;
            }
        }
        index += 1;
    }
    out
}

fn human_bytes(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    let value = bytes as f64;
    if value >= GIB {
        format!("{:.1}GB", value / GIB)
    } else {
        format!("{:.0}MB", value / MIB)
    }
}

fn main() -> anyhow::Result<()> {
    // 敏感配置（API key、域名、证书路径、内部地址）只从 .env / 环境变量读取。
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let _ = dotenvy::from_path(dir.join(".env"));
        }
    }
    let _ = dotenvy::dotenv();
    // release 是 GUI 子系统：从 cmd/PowerShell 跑 CLI 时挂到父控制台；
    // 双击/快捷方式（没有子命令）不挂，避免出现黑框。
    #[cfg(windows)]
    {
        let cli = std::env::args()
            .nth(1)
            .map(|arg| !arg.starts_with("--"))
            .unwrap_or(false);
        if cli {
            sdwd::desktop::attach_parent_console();
        }
    }
    // debug 构建还是控制台子系统：双击时藏掉独占的控制台窗口。
    sdwd::desktop::hide_console();

    // 任务栏分组 / 通知标题 / 开始菜单快捷方式都用同一个 AUMID。
    #[cfg(windows)]
    sdwd::winrt::claim_app_id();

    apply_default_paths();
    let home = std::env::var_os("SDW_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".sdw"));
    sdwd::logging::init(&home);
    sdwd::logging::install_panic_hook();
    sdwd::logging::log(
        sdwd::logging::Level::Info,
        "startup",
        serde_json::json!({
            "version": sdwd::bootstrap::VERSION,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "home": home.display().to_string(),
        }),
    );
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--stop-service") {
        sdwd::desktop::stop_background_service();
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("update") {
        return run_update(&args);
    }
    if args.get(1).map(String::as_str) == Some("logs") {
        return run_logs(&args);
    }
    if args.get(1).map(String::as_str) == Some("sources") {
        return run_sources(&args);
    }
    if args.get(1).map(String::as_str) == Some("style-assets") {
        return run_style_assets(&args);
    }
    if args.get(1).map(String::as_str) == Some("models") {
        return run_models(&args);
    }
    let service = args
        .iter()
        .any(|arg| arg == "--service" || arg == "--background");
    let desktop = args.iter().any(|arg| arg == "--desktop" || arg == "--open");
    let lan = args.iter().any(|arg| arg == "--lan");
    let insecure_lan = args.iter().any(|arg| arg == "--insecure-lan");
    let home = std::env::var("SDW_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(".sdw"));
    let tls_plan = sdwd::tls::resolve_tls(&home, lan, insecure_lan)?;
    let tls_enabled = !matches!(tls_plan, sdwd::tls::TlsPlan::None);
    let token_configured = std::env::var("SDW_TOKEN")
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false);
    // 安装版默认端口避开常见的 8801/8080/3000；SDW_ADDR 仍然优先。
    const DEFAULT_HTTP_PORT: u16 = 18765;
    let addr = std::env::var("SDW_ADDR").unwrap_or_else(|_| {
        if lan && !tls_enabled {
            format!("0.0.0.0:{DEFAULT_HTTP_PORT}")
        } else {
            format!("127.0.0.1:{DEFAULT_HTTP_PORT}")
        }
    });
    ensure_http_exposure_allowed(&addr, token_configured, insecure_lan)?;
    let tls_addr = std::env::var("SDW_TLS_ADDR").unwrap_or_else(|_| "0.0.0.0:8443".into());
    ensure_tls_exposure_allowed(&tls_plan, &tls_addr, token_configured, insecure_lan)?;
    if !is_loopback_addr(&addr) && !tls_enabled {
        eprintln!("warning: HTTP 明文监听 {addr}（没有 TLS）；只应在可信网络或本地测试使用");
    }
    sdwd::logging::log(
        sdwd::logging::Level::Info,
        "startup_mode",
        serde_json::json!({
            "desktop": desktop,
            "lan": lan,
            "insecure_lan": insecure_lan,
            "addr": addr,
            "tls": tls_enabled,
            "token_configured": token_configured,
        }),
    );
    if service {
        return run_service(addr, tls_plan, home);
    }
    if desktop {
        return run_desktop(addr, &args);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(run_server(addr, tls_plan, home))
}

/// 非回环监听必须要么有 token，要么显式 `--insecure-lan`（本地测试专用）。
fn ensure_http_exposure_allowed(
    addr: &str,
    token_configured: bool,
    insecure_lan: bool,
) -> anyhow::Result<()> {
    if is_loopback_addr(addr) || token_configured || insecure_lan {
        return Ok(());
    }
    anyhow::bail!(
        "拒绝把未鉴权的 HTTP 服务暴露到非回环地址 {addr}：\n\
         设置 SDW_TOKEN 启用鉴权，或使用 TLS；\n\
         仅本地测试可以显式加 --insecure-lan（明文且无鉴权，禁止用于生产）"
    )
}

/// 外部证书沿用严格门禁；自动自签 CA 的局域网入口由设备 token 中间件保护。
fn ensure_tls_exposure_allowed(
    tls_plan: &sdwd::tls::TlsPlan,
    tls_addr: &str,
    token_configured: bool,
    insecure_lan: bool,
) -> anyhow::Result<()> {
    if matches!(tls_plan, sdwd::tls::TlsPlan::None) {
        return Ok(());
    }
    if matches!(tls_plan, sdwd::tls::TlsPlan::SelfSigned(_)) {
        return Ok(());
    }
    if is_loopback_addr(tls_addr) || token_configured || insecure_lan {
        return Ok(());
    }
    anyhow::bail!(
        "拒绝把未鉴权的 HTTPS 服务暴露到非回环地址 {tls_addr}：\n\
         外部证书模式请设置 SDW_TOKEN；\n\
         需要自动生成可配对 CA 时不要配置 SDW_TLS_CERT / SDW_TLS_KEY"
    )
}

fn is_loopback_addr(addr: &str) -> bool {
    let host = if let Some(rest) = addr.strip_prefix('[') {
        rest.split(']').next().map(|host| format!("[{host}]"))
    } else {
        addr.rsplit_once(':')
            .map(|(host, _port)| host.to_string())
            .or_else(|| Some(addr.to_string()))
    };
    match host.as_deref() {
        Some("localhost" | "[::1]" | "::1") => true,
        Some(host) => host
            .parse::<std::net::IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false),
        None => false,
    }
}

async fn run_server(
    addr: String,
    tls_plan: sdwd::tls::TlsPlan,
    home: PathBuf,
) -> anyhow::Result<()> {
    let db_path = home.join("sdw.db");
    let db = Db::open(&db_path)?;
    let events = Arc::new(EventBus::default());
    let blobs = Arc::new(sdw_adapters::LocalBlobStore::new(&home));
    let thumbs = Arc::new(ThumbnailCache::new(&home));
    let pack_writer = Arc::new(LocalPackWriter::new(&home));
    let video_composer = Arc::new(FfmpegComposer::new(&home));
    let defaults_path = std::env::var("SDW_CONFIG_DEFAULTS")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("config/defaults.yaml"));
    let defaults = Arc::new(sdwd::bootstrap::load_config_defaults(&defaults_path));
    let token = std::env::var("SDW_TOKEN").ok();
    let tls_addr = std::env::var("SDW_TLS_ADDR").unwrap_or_else(|_| "0.0.0.0:8443".into());
    // TLS 端口给设备配对用：只有真的启用了 HTTPS 才返回地址。
    let tls_port = (!matches!(tls_plan, sdwd::tls::TlsPlan::None))
        .then(|| {
            tls_addr
                .rsplit_once(':')
                .and_then(|(_, port)| port.parse::<u16>().ok())
        })
        .flatten();
    let device_env = Arc::new(sdwd::device_env::LocalDeviceEnvironment::new(
        home.clone(),
        tls_port,
    ));
    let state = sdwd::bootstrap::build_state(
        Arc::new(db),
        events,
        blobs,
        thumbs,
        pack_writer,
        video_composer,
        defaults,
        token,
        &home,
        device_env,
        matches!(tls_plan, sdwd::tls::TlsPlan::SelfSigned(_)),
    )?;

    // 任务栏进度 + 系统通知：轮询本地作业表，谁跑的作业都能看到
    //（内部 worker、HTTP worker 或外部执行器），不依赖 SDW_WORKER_AUTO。
    #[cfg(windows)]
    spawn_native_monitor(state.jobs.clone());

    if worker_auto_enabled() {
        let concurrency = worker_concurrency();
        for _ in 0..concurrency {
            tokio::spawn(run_worker_loop(state.worker.clone()));
        }
    }

    // 公网中转：应用已有链路（没有就交给 spawn_enroll 自动申请）+ 守护 frpc。
    // 公网边界监听（127.0.0.1:18466）无论中转是否启用都会起，P2P 隧道也复用它。
    sdwd::relay::startup(state.clone()).await;
    // P2P 要等边界监听就绪后再公布 ticket。
    tokio::spawn(sdwd::p2p::startup(state.clone()));

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    let version = state.version.to_string();
    let router = sdwd::http::router(state);
    eprintln!(
        "sdwd v{version} listening on http://{addr} (db: {})",
        db_path.display()
    );

    let (tls_cert, tls_key, tls_kind) = match &tls_plan {
        sdwd::tls::TlsPlan::None => (None, None, ""),
        sdwd::tls::TlsPlan::External { cert, key } => {
            (Some(cert.clone()), Some(key.clone()), "external")
        }
        sdwd::tls::TlsPlan::SelfSigned(material) => (
            Some(material.cert.clone()),
            Some(material.key.clone()),
            "self-signed",
        ),
    };
    if let (Some(cert), Some(key), kind) = (tls_cert, tls_key, tls_kind) {
        let socket: std::net::SocketAddr = tls_addr.parse()?;
        // 依赖里同时启用了 aws-lc-rs 和 ring，rustls 不会自动选；显式装一个。
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let config = axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await?;
        let tls_router = router.clone();
        eprintln!("sdwd TLS listening on https://{tls_addr} ({kind})");
        if let sdwd::tls::TlsPlan::SelfSigned(material) = &tls_plan {
            eprintln!("local CA fingerprint: {}", material.fingerprint);
            eprintln!("CA file: {}", material.ca_pem.display());
        }
        tokio::spawn(async move {
            if let Err(error) = axum_server::bind_rustls(socket, config)
                .serve(tls_router.into_make_service_with_connect_info::<SocketAddr>())
                .await
            {
                eprintln!("TLS server error: {error}");
            }
        });
    }

    tokio::select! {
        result = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        ) => result?,
        _ = shutdown_signal() => {
            // 不等待 SSE 等长连接：本地服务收到信号就退出，由 SQLite WAL 兜底。
            sdwd::logging::log(
                sdwd::logging::Level::Info,
                "shutdown",
                serde_json::json!({ "reason": "signal" }),
            );
        }
    }
    Ok(())
}

fn worker_auto_enabled() -> bool {
    worker_auto_enabled_value(std::env::var("SDW_WORKER_AUTO").ok().as_deref())
}

fn worker_auto_enabled_value(raw: Option<&str>) -> bool {
    !matches!(
        raw.map(str::trim).map(str::to_ascii_lowercase).as_deref(),
        Some("0" | "false" | "off" | "no")
    )
}

fn worker_concurrency() -> usize {
    worker_concurrency_value(std::env::var("SDW_WORKER_CONCURRENCY").ok().as_deref())
}

fn worker_concurrency_value(raw: Option<&str>) -> usize {
    raw.and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(3)
        .clamp(1, 8)
}

async fn run_worker_loop(worker: Arc<sdw_app::worker::JobWorker>) {
    loop {
        match worker.run_once().await {
            Ok(WorkerOutcome::Idle) => {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Ok(WorkerOutcome::Failed(job)) => {
                sdwd::logging::log(
                    sdwd::logging::Level::Warn,
                    "job_failed",
                    serde_json::json!({
                        "job_id": job.id.to_string(),
                        "kind": job.kind,
                        "error": job.error,
                    }),
                );
            }
            Ok(_) => {}
            Err(error) => {
                sdwd::logging::log(
                    sdwd::logging::Level::Warn,
                    "job_worker_error",
                    serde_json::json!({ "error": error.to_string() }),
                );
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminate = match signal(SignalKind::terminate()) {
            Ok(signal) => signal,
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
                return;
            }
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// `sdwd logs upload [--note 说明]`：把本机日志 + 诊断信息发到分发机。
fn run_logs(args: &[String]) -> anyhow::Result<()> {
    match args.get(2).map(String::as_str).unwrap_or("upload") {
        "upload" => {
            let note = args
                .iter()
                .position(|arg| arg == "--note")
                .and_then(|index| args.get(index + 1))
                .cloned()
                .unwrap_or_default();
            let home = std::env::var("SDW_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from(".sdw"));
            let diagnostics = serde_json::json!({
                "cli": true,
                "version": sdwd::bootstrap::VERSION,
                "platform": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
                "home": home.display().to_string(),
            });
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            match runtime.block_on(sdwd::log_upload::upload(&home, &note, Some(diagnostics))) {
                Ok(result) => {
                    println!("{}", serde_json::to_string_pretty(&result)?);
                    Ok(())
                }
                Err(error) => {
                    eprintln!("logs upload failed: {error}");
                    std::process::exit(1);
                }
            }
        }
        other => anyhow::bail!("未知 logs 子命令：{other}（upload [--note 说明]）"),
    }
}

/// `sdwd update check|apply`：命令行检查/下载/安装，输出 JSON 便于脚本和验收。
fn run_update(args: &[String]) -> anyhow::Result<()> {
    let action = args.get(2).map(String::as_str).unwrap_or("check");
    let dry_run = args.iter().any(|arg| arg == "--dry-run");
    let home = std::env::var("SDW_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(".sdw"));
    let service = sdwd::update::UpdateService::from_env(home, sdwd::bootstrap::VERSION);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    match action {
        "check" => {
            let status = runtime.block_on(service.check());
            println!("{}", serde_json::to_string_pretty(&status)?);
            if status.error.is_some() {
                std::process::exit(1);
            }
        }
        "apply" => match runtime.block_on(service.apply(dry_run)) {
            Ok(result) => println!("{}", serde_json::to_string_pretty(&result)?),
            Err(error) => {
                eprintln!("update apply failed: {error}");
                std::process::exit(1);
            }
        },
        other => anyhow::bail!("未知 update 子命令：{other}（check | apply [--dry-run]）"),
    }
    Ok(())
}

fn run_desktop(addr: String, args: &[String]) -> anyhow::Result<()> {
    // 单实例：第二个 --desktop 只负责把已有窗口拉到前台，然后退出。
    // 注意这里只锁「界面」；后台服务是另一个进程、另一个互斥量。
    if !sdwd::desktop::claim_single_instance() {
        eprintln!("SDWorkflow 已在运行，已切换到已有窗口。");
        return Ok(());
    }

    // 前台界面与后台服务分离：先探测本地服务，连不上就自动拉起 sdwd --service。
    let target = local_addr(&addr);
    if !http_health_ok(&target) {
        if !sdwd::desktop::background_service_running() {
            // 没有服务在启动，但端口已经不可绑定：说明被别的程序占着，
            // 拉起后台服务只会白等 30 秒。直接按启动失败处理。
            if let Err(error) = std::net::TcpListener::bind(&addr) {
                return Err(desktop_startup_error(&format!(
                    "端口不可用（{addr}）：{error}"
                )));
            }
            let mut child = spawn_background_service(args)?;
            if !wait_for_health_or_child(&target, 30, &mut child) {
                sdwd::desktop::stop_background_service();
                return Err(desktop_startup_error(&format!(
                    "服务启动失败：后台服务没有就绪（{target}）"
                )));
            }
        } else if !wait_for_health(&target, 30) {
            sdwd::desktop::stop_background_service();
            return Err(desktop_startup_error(&format!(
                "服务启动失败：已有后台服务没有在 30 秒内就绪（{target}）"
            )));
        }
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let url = format!("http://{}/ui/?v={stamp}", local_addr(&addr));
    let window_result = sdwd::desktop::open_window(&url);
    if let Err(error) = &window_result {
        eprintln!("桌面壳启动失败，改用系统浏览器: {error}");
        sdwd::desktop::open_browser(&url);
        // 浏览器/其它客户端继续用后台服务；服务不动。
    }
    Ok(())
}

/// 启动后台服务：独立进程、无窗口、无控制台；父进程（前台界面）退出时一起退出。
fn spawn_background_service(args: &[String]) -> anyhow::Result<std::process::Child> {
    use std::process::{Command, Stdio};

    let exe =
        std::env::current_exe().map_err(|error| anyhow::anyhow!("拿不到当前 exe 路径：{error}"))?;
    let mut command = Command::new(exe);
    command.arg("--service");
    for arg in args.iter().skip(1) {
        if matches!(
            arg.as_str(),
            "--desktop" | "--open" | "--service" | "--background"
        ) {
            continue;
        }
        command.arg(arg);
    }
    command.stdin(Stdio::null());
    // 服务进程没有控制台；把输出落到 SDW_HOME/logs，排障时能直接看到崩溃/绑定错误。
    if let Ok(home) = std::env::var("SDW_HOME") {
        use std::fs::OpenOptions;
        let logs = PathBuf::from(home).join("logs");
        let _ = std::fs::create_dir_all(&logs);
        if let Ok(file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(logs.join("service-stdout.log"))
        {
            command.stdout(Stdio::from(file));
        }
        if let Ok(file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(logs.join("service-stderr.log"))
        {
            command.stderr(Stdio::from(file));
        }
    } else {
        command.stdout(Stdio::null()).stderr(Stdio::null());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW：release 是 GUI 子系统，这里再保险一点，不闪任何窗口。
        command.creation_flags(0x0800_0000);
    }
    let child = command
        .spawn()
        .map_err(|error| anyhow::anyhow!("启动后台服务失败：{error}"))?;
    sdwd::logging::log(
        sdwd::logging::Level::Info,
        "service_spawn",
        serde_json::json!({ "pid": child.id(), "addr": "auto" }),
    );
    Ok(child)
}

/// 后台服务：无界面、无托盘，只托管 HTTP/自动化；单实例运行。
fn run_service(addr: String, tls_plan: sdwd::tls::TlsPlan, home: PathBuf) -> anyhow::Result<()> {
    if !sdwd::desktop::claim_service_instance() {
        eprintln!("SDWorkflow 后台服务已在运行。");
        return Ok(());
    }
    sdwd::desktop::install_service_control();
    sdwd::logging::log(
        sdwd::logging::Level::Info,
        "service_start",
        serde_json::json!({ "addr": addr }),
    );
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(run_server(addr, tls_plan, home))
}

fn wait_for_health(target: &str, timeout_secs: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    while Instant::now() < deadline {
        if http_health_ok(target) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// 等后台服务就绪，同时盯着刚拉起的子进程：它提前退出（端口冲突/数据库损坏）
/// 就立刻失败，不要把用户晾在启动页上等满超时。
fn wait_for_health_or_child(
    target: &str,
    timeout_secs: u64,
    child: &mut std::process::Child,
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    while Instant::now() < deadline {
        if http_health_ok(target) {
            return true;
        }
        if matches!(child.try_wait(), Ok(Some(_))) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// 用最小 HTTP 请求确认监听者真的是我们的服务（而不是端口上别的进程）。
fn http_health_ok(target: &str) -> bool {
    use std::io::Write;
    let Ok(mut stream) = TcpStream::connect(target) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let request = format!("GET /health HTTP/1.1\r\nHost: {target}\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut buf = [0u8; 2048];
    let Ok(size) = stream.read(&mut buf) else {
        return false;
    };
    let text = String::from_utf8_lossy(&buf[..size]);
    text.starts_with("HTTP/1.1 200") && text.contains("\"status\":\"ok\"")
}

/// 桌面端启动失败：写 `SDW_HOME/logs/desktop.log`，并在 Windows 弹窗告知用户。
/// 自动化验收用 `SDW_NO_DIALOG=1` 跳过弹窗（仍然写日志、返回非零）。
fn desktop_startup_error(message: &str) -> anyhow::Error {
    let text = format!("SDWorkflow 启动失败：{message}");
    if let Some(home) = std::env::var_os("SDW_HOME") {
        let logs = PathBuf::from(home).join("logs");
        if std::fs::create_dir_all(&logs).is_ok() {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or_default();
            use std::io::Write;
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(logs.join("desktop.log"))
            {
                let _ = writeln!(file, "[{stamp}] {text}");
            }
        }
    }
    eprintln!("{text}");
    if std::env::var("SDW_NO_DIALOG").as_deref() != Ok("1") {
        sdwd::desktop::show_error(&text);
    }
    anyhow::anyhow!(text)
}

/// 绑定地址 -> 本机可访问地址（0.0.0.0/[::] 不能直接放进 WebView URL）。
fn local_addr(addr: &str) -> String {
    if let Some(rest) = addr.strip_prefix("0.0.0.0:") {
        format!("127.0.0.1:{rest}")
    } else if let Some(rest) = addr.strip_prefix("[::]:") {
        format!("127.0.0.1:{rest}")
    } else {
        addr.to_string()
    }
}

/// 安装包把 UI/配置放在 exe 同目录；源码运行时优先用当前目录。
fn apply_default_paths() {
    let cwd = std::env::current_dir().unwrap_or_default();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(PathBuf::from))
        .unwrap_or_default();
    let root = if cwd.join("ui/dist/index.html").exists() {
        cwd
    } else {
        exe_dir
    };

    set_if_unset("SDW_UI_DIR", root.join("ui/dist"));
    set_if_unset("SDW_CONFIG_DEFAULTS", root.join("config/defaults.yaml"));
    set_if_unset("SDW_PRICING", root.join("config/pricing.yaml"));
    set_if_unset("SDW_BUDGET", root.join("config/budget.yaml"));
    set_if_unset("SDW_SOURCES", root.join("config/sources.yaml"));
    set_if_unset("SDW_MODELS_LOCK", root.join("config/models.lock.yaml"));

    if std::env::var_os("SDW_HOME").is_none() {
        #[cfg(windows)]
        let home = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|path| path.join("SDWorkflow"))
            .unwrap_or_else(|| root.join(".sdw"));
        #[cfg(not(windows))]
        let home = root.join(".sdw");
        std::env::set_var("SDW_HOME", home);
    }

    // 安装器把 ffmpeg/ffprobe 装在 exe 同目录的 bin/（或 SDW_HOME/bin），
    // 放进 PATH 后 FfmpegComposer/ffprobe 直接就能找到，不用用户自己配环境变量。
    let home = std::env::var_os("SDW_HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    prepend_paths(&[root.join("bin"), home.join("bin")]);
}

fn prepend_paths(dirs: &[PathBuf]) {
    let mut parts: Vec<PathBuf> = dirs.iter().filter(|dir| dir.is_dir()).cloned().collect();
    if parts.is_empty() {
        return;
    }
    if let Some(existing) = std::env::var_os("PATH") {
        parts.extend(std::env::split_paths(&existing));
    }
    if let Ok(joined) = std::env::join_paths(parts) {
        std::env::set_var("PATH", joined);
    }
}

fn set_if_unset(key: &str, value: PathBuf) {
    if std::env::var_os(key).is_none() {
        std::env::set_var(key, value);
    }
}

/// 任务栏进度 + 作业完成/失败通知。轮询本地作业表（2 秒一次），
/// 只对「状态发生变化」或「最近新建的作业」发通知，避免启动时把历史作业全弹一遍。
#[cfg(windows)]
fn spawn_native_monitor(jobs: std::sync::Arc<sdw_app::job::JobService>) {
    use sdw_domain::job::JobState;
    use std::collections::HashMap;

    tokio::spawn(async move {
        let mut known: HashMap<String, JobState> = HashMap::new();
        let mut primed = false;
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let Ok(page) = jobs.list(None, 50, None) else {
                continue;
            };
            let running = page
                .items
                .iter()
                .filter(|job| job.state == JobState::Running)
                .count();
            sdwd::winrt::progress(0, 0, if running > 0 { "indeterminate" } else { "none" });

            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            for job in &page.items {
                let id = job.id.to_string();
                let prev = known.insert(id.clone(), job.state);
                if !primed {
                    continue;
                }
                let changed = prev.map(|p| p != job.state).unwrap_or(false);
                // 新作业可能在两次轮询之间就跑完了：5 分钟内新建的也通知。
                let fresh = prev.is_none() && job.created_at >= now_ms - 5 * 60 * 1000;
                if !changed && !fresh {
                    continue;
                }
                match job.state {
                    JobState::Succeeded => {
                        sdwd::winrt::notify(
                            "任务完成",
                            &format!("{} 已完成", native_job_kind(job.kind)),
                            &id,
                        );
                        sdwd::winrt::flash();
                    }
                    JobState::Failed => {
                        let error = job.error.clone().unwrap_or_else(|| "执行失败".into());
                        sdwd::winrt::notify(
                            "任务失败",
                            &format!("{} · {error}", native_job_kind(job.kind)),
                            &id,
                        );
                        sdwd::winrt::flash();
                    }
                    _ => {}
                }
            }
            primed = true;
            if known.len() > 500 {
                // 只保留最近一页，防止长期运行内存增长；下一轮重新建立基线。
                known.clear();
                primed = false;
            }
        }
    });
}

#[cfg(windows)]
fn native_job_kind(kind: sdw_domain::job::JobKind) -> &'static str {
    use sdw_domain::job::JobKind;
    match kind {
        JobKind::Text => "文本",
        JobKind::Image => "图片",
        JobKind::Video => "视频",
        JobKind::Audio => "音频",
        JobKind::Asr => "转写",
        JobKind::Vision => "视觉",
        JobKind::Other => "任务",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_detection_handles_ipv4_ipv6_and_hostname() {
        assert!(is_loopback_addr("127.0.0.1:8801"));
        assert!(is_loopback_addr("127.0.0.5:8801"));
        assert!(is_loopback_addr("localhost:8801"));
        assert!(is_loopback_addr("[::1]:8801"));
        assert!(is_loopback_addr("::1:8801"));
        assert!(!is_loopback_addr("0.0.0.0:8801"));
        assert!(!is_loopback_addr("192.168.1.10:8801"));
        assert!(!is_loopback_addr("[::]:8801"));
    }

    #[test]
    fn non_loopback_requires_token_or_explicit_insecure_flag() {
        assert!(ensure_http_exposure_allowed("127.0.0.1:8801", false, false).is_ok());
        assert!(ensure_http_exposure_allowed("127.0.0.1:8801", true, false).is_ok());
        assert!(ensure_http_exposure_allowed("0.0.0.0:8801", true, false).is_ok());
        assert!(ensure_http_exposure_allowed("0.0.0.0:8801", false, true).is_ok());
        assert!(ensure_http_exposure_allowed("192.168.1.10:8801", false, false).is_err());
    }

    #[test]
    fn non_loopback_tls_requires_token() {
        use sdwd::tls::{TlsMaterial, TlsPlan};

        let external = TlsPlan::External {
            cert: PathBuf::from("cert.pem"),
            key: PathBuf::from("key.pem"),
        };
        let self_signed = TlsPlan::SelfSigned(TlsMaterial {
            dir: PathBuf::from("."),
            ca_pem: PathBuf::from("ca.pem"),
            cert: PathBuf::from("server.pem"),
            key: PathBuf::from("server.key"),
            fingerprint: "0".repeat(64),
        });

        // 未启用 TLS 或自动自签（由设备 token 中间件保护）时不走外部证书门禁。
        assert!(ensure_tls_exposure_allowed(&TlsPlan::None, "0.0.0.0:8443", false, false).is_ok());
        assert!(ensure_tls_exposure_allowed(&self_signed, "0.0.0.0:8443", false, false).is_ok());

        // 外部证书仍要求回环、token 或显式 insecure-lan。
        assert!(ensure_tls_exposure_allowed(&external, "127.0.0.1:8443", false, false).is_ok());
        assert!(ensure_tls_exposure_allowed(&external, "0.0.0.0:8443", true, false).is_ok());
        assert!(ensure_tls_exposure_allowed(&external, "0.0.0.0:8443", false, true).is_ok());
        assert!(ensure_tls_exposure_allowed(&external, "0.0.0.0:8443", false, false).is_err());
    }

    #[test]
    fn worker_defaults_to_auto_and_accepts_parallel_override() {
        assert!(worker_auto_enabled_value(None));
        assert!(worker_auto_enabled_value(Some("1")));
        assert!(!worker_auto_enabled_value(Some("0")));
        assert!(!worker_auto_enabled_value(Some("off")));
        assert_eq!(worker_concurrency_value(None), 3);
        assert_eq!(worker_concurrency_value(Some("6")), 6);
        assert_eq!(worker_concurrency_value(Some("0")), 1);
        assert_eq!(worker_concurrency_value(Some("99")), 8);
        assert_eq!(worker_concurrency_value(Some("bad")), 3);
    }
}
