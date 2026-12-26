//! Standalone self-hosted Speech Bee web server binary.
//!
//! Runs the full Rust core (TTS, STT, voice cloning, VietSub/dubbing studio, queue worker, SQLite store)
//! over HTTP + SSE and serves the built React frontend from `dist/`.

use speech_bee_lib::{
    app_state::AppState,
    dubbing,
    runtime,
    web::{self, WebConfig},
};
use std::{
    net::SocketAddr,
    path::PathBuf,
    process::ExitCode,
    sync::Arc,
};

struct CliArgs {
    host: String,
    port: u16,
    web_dir: Option<PathBuf>,
    token: Option<String>,
}

fn parse_args() -> Result<CliArgs, String> {
    let mut host = std::env::var("SPEECH_BEE_HOST").unwrap_or_else(|_| "127.0.0.1".to_owned());
    let mut port: u16 = std::env::var("SPEECH_BEE_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3000);
    let mut web_dir = std::env::var_os("SPEECH_BEE_WEB_DIR").map(PathBuf::from);
    let mut token = std::env::var("SPEECH_BEE_TOKEN").ok().filter(|t| !t.trim().is_empty());

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--host" => host = args.next().ok_or("Thiếu giá trị cho --host")?,
            "--port" => {
                let raw = args.next().ok_or("Thiếu giá trị cho --port")?;
                port = raw.parse().map_err(|_| format!("Cổng không hợp lệ: {raw}"))?;
            }
            "--web-dir" => web_dir = Some(PathBuf::from(args.next().ok_or("Thiếu giá trị cho --web-dir")?)),
            "--token" => token = Some(args.next().ok_or("Thiếu giá trị cho --token")?).filter(|t| !t.trim().is_empty()),
            "--lan" => host = "0.0.0.0".to_owned(),
            "-h" | "--help" => {
                println!(
                    "Speech Bee Web Server v{}\n\n\
                     Cách dùng:\n  speech-bee-server [tùy chọn]\n\n\
                     Tùy chọn:\n  \
                       --host <ip>        Địa chỉ lắng nghe (mặc định: 127.0.0.1, biến SPEECH_BEE_HOST)\n  \
                       --lan              Mở cho mạng LAN (tương đương --host 0.0.0.0)\n  \
                       --port <cổng>      Cổng HTTP (mặc định: 3000, biến SPEECH_BEE_PORT)\n  \
                       --web-dir <thư-mục> Thư mục chứa giao diện đã build (mặc định: tự tìm dist/)\n  \
                       --token <mã>       Bật bảo vệ bằng mã truy cập (biến SPEECH_BEE_TOKEN)\n\n\
                     Biến môi trường bổ sung:\n  \
                       SPEECH_BEE_HOME     Thư mục chứa engines/ và models/\n  \
                       SPEECH_BEE_DATA_DIR Thư mục lưu speech-bee.db, bản đọc và bản lồng tiếng",
                    env!("CARGO_PKG_VERSION")
                );
                std::process::exit(0);
            }
            other => return Err(format!("Tham số không hợp lệ: {other} (dùng --help để xem hướng dẫn)")),
        }
    }
    Ok(CliArgs { host, port, web_dir, token })
}

fn find_web_dir(explicit: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(dir) = explicit {
        return Some(dir);
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().skip(1) {
            let candidate = ancestor.join("dist");
            if candidate.join("index.html").is_file() {
                return Some(candidate);
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors() {
            let candidate = ancestor.join("dist");
            if candidate.join("index.html").is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn main() -> ExitCode {
    // The server also starts itself as a helper process for UVR-MDX-NET voice removal.
    if let Some(done) = dubbing::remove_voice::run_as_helper() {
        return done;
    }

    let cli = match parse_args() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Lỗi: {e}");
            return ExitCode::FAILURE;
        }
    };

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("cannot start tokio runtime");

    rt.block_on(async move {
        runtime::set_handle(tokio::runtime::Handle::current());

        let state = match AppState::init_standalone() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("Không khởi động được Speech Bee Server: {e}");
                return ExitCode::FAILURE;
            }
        };

        dubbing::queue_worker::start(&state);

        let web_dir = find_web_dir(cli.web_dir);
        let addr: SocketAddr = match format!("{}:{}", cli.host, cli.port).parse() {
            Ok(a) => a,
            Err(e) => {
                eprintln!("Địa chỉ {}:{} không hợp lệ: {e}", cli.host, cli.port);
                return ExitCode::FAILURE;
            }
        };

        let listener = match tokio::net::TcpListener::bind(addr).await {
            Ok(l) => l,
            Err(e) => {
                eprintln!("Không mở được cổng {addr}: {e}");
                return ExitCode::FAILURE;
            }
        };

        println!("====================================================");
        println!(" Speech Bee Web Server v{}", env!("CARGO_PKG_VERSION"));
        println!(" Địa chỉ : http://{addr}");
        println!(" Thư mục AI  : {}", state.root.path().display());
        println!(" Dữ liệu     : {}", state.data_dir.display());
        match &web_dir {
            Some(dir) => println!(" Giao diện   : {}", dir.display()),
            None => println!(" Giao diện   : chưa tìm thấy dist/ (chạy `npm run build` hoặc `npm run web:dev`)"),
        }
        println!(" Bảo mật     : {}", if cli.token.is_some() { "Đã bật mã truy cập" } else { "Không mật khẩu (chỉ nên dùng nội bộ)" });
        println!("====================================================");

        let app = web::router(WebConfig {
            state: state.clone(),
            web_dir,
            token: cli.token.map(Arc::new),
        });

        let shutdown_state = state.clone();
        let serve = axum::serve(listener, app).with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            println!("\nĐang dừng Speech Bee Server...");
        });

        let result = serve.await;
        shutdown_state.shutdown();
        match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("Lỗi máy chủ: {e}");
                ExitCode::FAILURE
            }
        }
    })
}
