use crate::backend::ffmpeg::ToggleResult;
use crate::backend::RecorderManager;
use crate::config::AppConfig;
use anyhow::{Context, Result};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use parking_lot::Mutex;
use std::sync::Arc;

pub fn control_socket_path() -> PathBuf {
    let base = directories::ProjectDirs::from("dev", "capture", "capture")
        .map(|d| {
            d.runtime_dir()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| d.cache_dir().to_path_buf())
        })
        .unwrap_or_else(|| std::env::temp_dir().join("capture"));
    base.join("control.sock")
}

pub fn start_control_server(
    manager: Arc<RecorderManager>,
    config: Arc<Mutex<AppConfig>>,
) -> Result<()> {
    let path = control_socket_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    if path.exists() {
        let _ = std::fs::remove_file(&path);
    }
    let listener = UnixListener::bind(&path)
        .with_context(|| format!("failed to bind control socket {}", path.display()))?;
    tracing::info!("control socket listening at {}", path.display());

    std::thread::spawn(move || {
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    let manager = manager.clone();
                    let config = config.clone();
                    std::thread::spawn(move || {
                        let _ = handle_client(stream, manager, config);
                    });
                }
                Err(e) => {
                    tracing::warn!("control socket accept error: {e}");
                }
            }
        }
    });
    Ok(())
}

fn handle_client(stream: UnixStream, manager: Arc<RecorderManager>, config: Arc<Mutex<AppConfig>>) -> Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut writer = stream;
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let cmd = line.trim().to_lowercase();
    let response = match cmd.as_str() {
        "status" => {
            let st = manager.status();
            serde_json::to_string(&st).unwrap_or_else(|_| "{\"state\":\"unknown\"}".into())
        }
        "start" => {
            let cfg = config.lock().clone();
            match manager.start(&cfg) {
                Ok(p) => format!("ok: started {}", p.display()),
                Err(e) => format!("error: {e}"),
            }
        }
        "stop" => match manager.stop() {
            Ok(Some(p)) => format!("ok: saved {}", p.display()),
            Ok(None) => "ok: stopped".to_string(),
            Err(e) => format!("error: {e}"),
        },
        "pause" => match manager.pause() {
            Ok(()) => "ok: paused".to_string(),
            Err(e) => format!("error: {e}"),
        },
        "resume" => match manager.resume() {
            Ok(()) => "ok: resumed".to_string(),
            Err(e) => format!("error: {e}"),
        },
        "toggle" => {
            let cfg = config.lock().clone();
            match manager.toggle(&cfg) {
                Ok(ToggleResult::Started(p)) => format!("ok: started {}", p.display()),
                Ok(ToggleResult::Stopped(Some(p))) => format!("ok: saved {}", p.display()),
                Ok(ToggleResult::Stopped(None)) => "ok: stopped".to_string(),
                Err(e) => format!("error: {e}"),
            }
        }
        _ => format!("error: unknown command '{cmd}' (expected start|stop|toggle|pause|resume|status)"),
    };
    writer.write_all(response.as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}
