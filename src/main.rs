use chuni_picker_live::bili_client::run_bili_supervisor;
use chuni_picker_live::config::AppConfig;
use chuni_picker_live::hotkey::spawn_global_hotkeys;
use chuni_picker_live::queue::{run_chuni_poller, AppState};
use chuni_picker_live::web_server::build_router;
use std::net::{IpAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::watch;

fn detect_lan_ipv4() -> Option<String> {
    for target in ["223.5.5.5:53", "8.8.8.8:53"] {
        let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
            continue;
        };
        if sock.connect(target).is_ok() {
            if let Ok(local) = sock.local_addr() {
                if let IpAddr::V4(ip) = local.ip() {
                    let oct = ip.octets();
                    let is_fake_tun = oct[0] == 198 && (oct[1] == 18 || oct[1] == 19);
                    if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() && !is_fake_tun {
                        return Some(ip.to_string());
                    }
                }
            }
        }
    }
    None
}

fn parse_config_path() -> PathBuf {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--config" {
            if let Some(p) = args.next() {
                return PathBuf::from(p);
            }
        }
    }
    PathBuf::from("config.toml")
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "chuni_picker_live=info".into()),
        )
        .init();

    let cfg_path = parse_config_path();
    let cfg = match AppConfig::load_or_default(&cfg_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[ChuniPicker-Live] 加载配置失败 ({}): {}", cfg_path.display(), e);
            std::process::exit(1);
        }
    };
    if !cfg_path.exists() {
        let _ = cfg.save(&cfg_path);
    }

    let bind_addr = cfg.server.bind.clone();
    let (reload_tx, reload_rx) = watch::channel(0u64);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let state = AppState::new(cfg, Some(cfg_path.clone()), reload_tx);

    let poller_handle = tokio::spawn(run_chuni_poller(Arc::clone(&state), shutdown_rx.clone()));
    let bili_handle = tokio::spawn(run_bili_supervisor(
        Arc::clone(&state),
        reload_rx,
        shutdown_rx.clone(),
    ));
    spawn_global_hotkeys(Arc::clone(&state), shutdown_rx.clone());

    let listener = match TcpListener::bind(&bind_addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[ChuniPicker-Live] 绑定地址 {bind_addr} 失败: {e}");
            std::process::exit(1);
        }
    };
    println!("====================================================");
    println!("  ChuniPicker-Live 已启动");
    if let Ok(addr) = listener.local_addr() {
        if addr.ip().is_unspecified() {
            let port = addr.port();
            println!("  监听地址   : {bind_addr}");
            println!("  本机控制台 : http://127.0.0.1:{port}/");
            println!("  本机 OBS   : http://127.0.0.1:{port}/obs");
            if let Some(lan_ip) = detect_lan_ipv4() {
                println!("  局域网控制台: http://{lan_ip}:{port}/");
                println!("  局域网 OBS : http://{lan_ip}:{port}/obs");
            }
        } else {
            println!("  控制台地址 : http://{bind_addr}/");
            println!("  OBS 歌单页 : http://{bind_addr}/obs");
        }
    } else {
        println!("  控制台地址 : http://{bind_addr}/");
        println!("  OBS 歌单页 : http://{bind_addr}/obs");
    }
    println!("  配置文件   : {}", cfg_path.display());
    println!("====================================================");

    let app = build_router(Arc::clone(&state));
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            println!("\n[ChuniPicker-Live] 正在安全退出并关闭 B 站场次...");
        })
        .await
        .expect("axum serve");

    let _ = shutdown_tx.send(true);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(4), bili_handle).await;
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), poller_handle).await;
}
