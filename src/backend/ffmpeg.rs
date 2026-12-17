use crate::backend::audio;
use crate::backend::display::{self, DisplayInfo, SessionType};
use crate::backend::state::{RecordingState, RecordingStatus};
use crate::config::{AppConfig, CaptureMode};
use anyhow::{anyhow, Context, Result};
use parking_lot::Mutex;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct RecordingHandle {
    pub output_path: PathBuf,
    pub started_at: Instant,
}

pub struct FfmpegRecorder {
    inner: Arc<Mutex<Inner>>,
}

struct Inner {
    status: RecordingStatus,
    child: Option<Child>,
    started_at: Option<Instant>,
    paused_accum: Duration,
    pause_started: Option<Instant>,
    output_path: Option<PathBuf>,
    /// For portal sessions we may need to keep a node id around; stored as metadata.
    portal_node_id: Option<u32>,
    /// keep restore token / session info as string for debugging
    portal_restore_token: Option<String>,
}

impl Default for FfmpegRecorder {
    fn default() -> Self {
        Self::new()
    }
}

impl FfmpegRecorder {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                status: RecordingStatus::default(),
                child: None,
                started_at: None,
                paused_accum: Duration::ZERO,
                pause_started: None,
                output_path: None,
                portal_node_id: None,
                portal_restore_token: None,
            })),
        }
    }

    pub fn status(&self) -> RecordingStatus {
        let mut inner = self.inner.lock();
        // refresh elapsed
        if let Some(started) = inner.started_at {
            let paused = inner.paused_accum
                + inner.pause_started.map(|p| p.elapsed()).unwrap_or(Duration::ZERO);
            let elapsed = started.elapsed().saturating_sub(paused);
            inner.status.elapsed_seconds = elapsed.as_secs();
        }
        // detect unexpected exit
        if matches!(inner.status.state, RecordingState::Recording | RecordingState::Paused | RecordingState::Stopping) {
            if let Some(child) = inner.child.as_mut() {
                match child.try_wait() {
                    Ok(Some(exit)) => {
                        if inner.status.state == RecordingState::Stopping {
                            inner.status.state = RecordingState::Idle;
                            inner.status.message = Some(format!("Saved recording ({})", exit));
                        } else if exit.success() {
                            inner.status.state = RecordingState::Idle;
                            inner.status.message = Some("Recording finished".to_string());
                        } else {
                            inner.status.state = RecordingState::Failed;
                            inner.status.message = Some(format!("ffmpeg exited with {exit}"));
                        }
                        inner.child = None;
                        inner.pause_started = None;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        inner.status.state = RecordingState::Failed;
                        inner.status.message = Some(format!("failed to poll ffmpeg: {e}"));
                        inner.child = None;
                    }
                }
            }
        }
        inner.status.clone()
    }

    pub fn start(&self, config: &AppConfig, portal_node: Option<u32>) -> Result<PathBuf> {
        let mut inner = self.inner.lock();
        if !inner.status.state.can_start() {
            return Err(anyhow!("cannot start while state is {}", inner.status.state));
        }
        inner.status.state = RecordingState::Starting;
        inner.status.message = Some("Starting recorder...".to_string());
        inner.portal_node_id = portal_node;

        let output_path = config.resolve_output_path()?;
        let plan = build_ffmpeg_plan(config, portal_node, &output_path)?;
        tracing::info!("ffmpeg command: {:?}", plan.display_cmd());

        let mut cmd = Command::new(&plan.program);
        cmd.args(&plan.args);
        cmd.stdin(Stdio::piped());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        match cmd.spawn() {
            Ok(child) => {
                inner.started_at = Some(Instant::now());
                inner.paused_accum = Duration::ZERO;
                inner.pause_started = None;
                inner.output_path = Some(output_path.clone());
                inner.status = RecordingStatus {
                    state: RecordingState::Recording,
                    output_path: Some(output_path.to_string_lossy().to_string()),
                    message: Some(format!("Recording to {}", output_path.display())),
                    started_at_epoch_ms: Some(chrono::Local::now().timestamp_millis()),
                    elapsed_seconds: 0,
                    mode: config.capture.mode.label().to_string(),
                };
                inner.child = Some(child);
                Ok(output_path)
            }
            Err(e) => {
                inner.status.state = RecordingState::Failed;
                inner.status.message = Some(format!("Failed to start ffmpeg: {e}"));
                Err(anyhow!("failed to start ffmpeg: {e}"))
            }
        }
    }

    pub fn pause(&self) -> Result<()> {
        let mut inner = self.inner.lock();
        if !inner.status.state.can_pause() {
            return Err(anyhow!("cannot pause while state is {}", inner.status.state));
        }
        let pid = inner.child.as_ref().map(|c| c.id()).ok_or_else(|| anyhow!("no recorder process"))?;
        // SIGSTOP pauses the ffmpeg process (capture + encode). Simple and reliable on Linux.
        let rc = unsafe { libc::kill(pid as i32, libc::SIGSTOP) };
        if rc != 0 {
            return Err(anyhow!("failed to SIGSTOP ffmpeg: {}", std::io::Error::last_os_error()));
        }
        inner.pause_started = Some(Instant::now());
        inner.status.state = RecordingState::Paused;
        inner.status.message = Some("Recording paused".to_string());
        Ok(())
    }

    pub fn resume(&self) -> Result<()> {
        let mut inner = self.inner.lock();
        if !inner.status.state.can_resume() {
            return Err(anyhow!("cannot resume while state is {}", inner.status.state));
        }
        let pid = inner.child.as_ref().map(|c| c.id()).ok_or_else(|| anyhow!("no recorder process"))?;
        let rc = unsafe { libc::kill(pid as i32, libc::SIGCONT) };
        if rc != 0 {
            return Err(anyhow!("failed to SIGCONT ffmpeg: {}", std::io::Error::last_os_error()));
        }
        if let Some(p) = inner.pause_started.take() {
            inner.paused_accum += p.elapsed();
        }
        inner.status.state = RecordingState::Recording;
        inner.status.message = Some("Recording resumed".to_string());
        Ok(())
    }

    pub fn stop(&self) -> Result<Option<PathBuf>> {
        let mut inner = self.inner.lock();
        if !inner.status.state.can_stop() {
            return Err(anyhow!("cannot stop while state is {}", inner.status.state));
        }
        inner.status.state = RecordingState::Stopping;
        inner.status.message = Some("Stopping recorder...".to_string());

        // If paused, resume first so ffmpeg can finalize cleanly.
        if let Some(p) = inner.pause_started.take() {
            inner.paused_accum += p.elapsed();
        }
        if let Some(child) = inner.child.as_mut() {
            let pid = child.id() as i32;
            unsafe { libc::kill(pid, libc::SIGCONT); }
            // Ask ffmpeg to quit gracefully by writing 'q' to stdin.
            let mut sent_q = false;
            if let Some(stdin) = child.stdin.as_mut() {
                if stdin.write_all(b"q\n").is_ok() {
                    let _ = stdin.flush();
                    sent_q = true;
                }
            }
            if !sent_q {
                unsafe { libc::kill(pid, libc::SIGINT); }
            }
            // Wait for finalize (bounded).
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match child.try_wait() {
                    Ok(Some(_exit)) => {
                        inner.child = None;
                        inner.status.state = RecordingState::Idle;
                        inner.status.message = Some("Recording saved".to_string());
                        let path = inner.output_path.clone();
                        inner.pause_started = None;
                        return Ok(path);
                    }
                    Ok(None) => {
                        if Instant::now() > deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            inner.child = None;
                            inner.status.state = RecordingState::Failed;
                            inner.status.message = Some("ffmpeg did not exit in time; killed".to_string());
                            let path = inner.output_path.clone();
                            return Ok(path);
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Err(e) => {
                        inner.child = None;
                        inner.status.state = RecordingState::Failed;
                        inner.status.message = Some(format!("Error waiting for ffmpeg: {e}"));
                        return Err(anyhow!(e));
                    }
                }
            }
        }
        let path = inner.output_path.clone();
        inner.status.state = RecordingState::Idle;
        Ok(path)
    }

    pub fn toggle(&self, config: &AppConfig, portal_node: Option<u32>) -> Result<ToggleResult> {
        let state = self.status().state;
        if state.can_stop() {
            let path = self.stop()?;
            return Ok(ToggleResult::Stopped(path));
        }
        if state.can_start() {
            let path = self.start(config, portal_node)?;
            return Ok(ToggleResult::Started(path));
        }
        Err(anyhow!("cannot toggle while state is {}", state))
    }
}

#[derive(Debug)]
pub enum ToggleResult {
    Started(PathBuf),
    Stopped(Option<PathBuf>),
}

#[derive(Debug, Clone)]
pub struct FfmpegPlan {
    pub program: String,
    pub args: Vec<String>,
}

impl FfmpegPlan {
    pub fn display_cmd(&self) -> String {
        let mut s = self.program.clone();
        for a in &self.args {
            s.push(' ');
            if a.contains(' ') { s.push_str(&format!("'{}'", a)); } else { s.push_str(a); }
        }
        s
    }
}

pub fn build_ffmpeg_plan(config: &AppConfig, portal_node: Option<u32>, output: &PathBuf) -> Result<FfmpegPlan> {
    let program = "ffmpeg".to_string();
    let mut args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(), "warning".into(),
        "-y".into(),
    ];

    let session = display::session_type();
    let mode = &config.capture.mode;

    // Video input
    match session {
        SessionType::Wayland => {
            build_wayland_video_input(&mut args, config, portal_node)?;
        }
        SessionType::X11 | SessionType::Unknown => {
            build_x11_video_input(&mut args, config)?;
        }
    }

    // Audio inputs
    let mut audio_inputs: Vec<String> = Vec::new();
    if config.audio.system_audio {
        if let Some(src) = audio::resolve_system_source(&config.audio.system_source) {
            audio_inputs.push(src);
        } else {
            tracing::warn!("system audio requested but no source found");
        }
    }
    if config.audio.microphone {
        if let Some(src) = audio::resolve_mic_source(&config.audio.mic_source) {
            audio_inputs.push(src);
        } else {
            tracing::warn!("microphone requested but no source found");
        }
    }

    for src in &audio_inputs {
        args.push("-f".into()); args.push("pulse".into());
        args.push("-thread_queue_size".into()); args.push("1024".into());
        args.push("-i".into()); args.push(src.clone());
    }

    // Filters / mapping
    // Video is input 0.
    let has_audio = !audio_inputs.is_empty();
    let video_filter = build_video_filter(config);
    if let Some(vf) = video_filter {
        args.push("-vf".into());
        args.push(vf);
    }

    // Audio mixing
    if audio_inputs.len() == 1 {
        args.push("-map".into()); args.push("0:v".into());
        args.push("-map".into()); args.push("1:a".into());
    } else if audio_inputs.len() >= 2 {
        // amix the two inputs (system=1, mic=2)
        args.push("-filter_complex".into());
        args.push("[1:a][2:a]amix=inputs=2:duration=longest:dropout_transition=2[aout]".into());
        args.push("-map".into()); args.push("0:v".into());
        args.push("-map".into()); args.push("[aout]".into());
    } else {
        args.push("-map".into()); args.push("0:v".into());
    }

    // Encoding
    apply_encoding_args(&mut args, config, has_audio)?;

    // Output
    args.push(output.to_string_lossy().to_string());

    Ok(FfmpegPlan { program, args })
}

fn build_wayland_video_input(args: &mut Vec<String>, config: &AppConfig, portal_node: Option<u32>) -> Result<()> {
    // On Wayland we rely on the portal/PipeWire source.
    // If a portal node was provided, capture it via ffmpeg's pipewire demuxer.
    // Otherwise, try to capture the default pipewire source (node 0 / default) which may work in some setups,
    // but generally the portal node is required.
    let fps = config.capture.fps.max(1).to_string();
    args.push("-f".into()); args.push("pipewire".into());
    args.push("-framerate".into()); args.push(fps);
    // draw_mouse isn't a pipewire demuxer option; cursor is handled by portal.
    if let Some(node) = portal_node {
        args.push("-i".into()); args.push(node.to_string());
    } else {
        // Best-effort fallback: use default source. This may fail if no node is exposed.
        // Also try using the screen capture via xdg-desktop-portal through gst pipewiresrc is not here; we use ffmpeg.
        // We pass "default" which ffmpeg pipewire device may interpret; if not, user needs portal flow.
        args.push("-i".into()); args.push("default".into());
    }
    // Note: for region/display selection on Wayland, the portal session defines the source.
    // The mode is honored by how the portal session is created (see portal module).
    let _ = config;
    Ok(())
}

fn build_x11_video_input(args: &mut Vec<String>, config: &AppConfig) -> Result<()> {
    let fps = config.capture.fps.max(1).to_string();
    let display_env = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".to_string());

    let displays = display::list_displays();
    let (target_display, geometry) = resolve_x11_target(config, &displays);

    let input = match &geometry {
        Some(g) => format!("{}+{},{}", target_display, g.x, g.y),
        None => target_display.clone(),
    };

    // size arg
    let size = geometry.as_ref().map(|g| format!("{}x{}", g.width, g.height))
        .or_else(|| {
            // full screen size from xrandr default? let ffmpeg detect; but x11grab usually needs -video_size for region
            None
        });

    args.push("-f".into()); args.push("x11grab".into());
    args.push("-framerate".into()); args.push(fps);
    if let Some(s) = size {
        args.push("-video_size".into()); args.push(s);
    }
    let draw_mouse = if config.capture.show_cursor { "1" } else { "0" };
    args.push("-draw_mouse".into()); args.push(draw_mouse.into());
    // For region capture, allow following mouse? no.
    args.push("-i".into()); args.push(input);

    let _ = displays;
    Ok(())
}

#[derive(Debug, Clone)]
struct Geometry {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

fn resolve_x11_target(config: &AppConfig, displays: &[DisplayInfo]) -> (String, Option<Geometry>) {
    let display_env = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".to_string());
    match config.capture.mode {
        CaptureMode::Fullscreen | CaptureMode::Workspace => {
            (display_env, None)
        }
        CaptureMode::AllDisplays => {
            // x11grab on root captures the whole virtual screen spanning all displays.
            (display_env, None)
        }
        CaptureMode::Display => {
            if let Some(target) = &config.capture.display_target {
                if let Some(d) = displays.iter().find(|d| d.name == *target || d.label().contains(target)) {
                    return (display_env, Some(Geometry { x: d.x, y: d.y, width: d.width, height: d.height }));
                }
                // maybe "0"/"1" index
                if let Ok(idx) = target.parse::<usize>() {
                    if let Some(d) = displays.get(idx) {
                        return (display_env, Some(Geometry { x: d.x, y: d.y, width: d.width, height: d.height }));
                    }
                }
            }
            // fallback to primary
            if let Some(d) = displays.iter().find(|d| d.primary).or_else(|| displays.first()) {
                return (display_env, Some(Geometry { x: d.x, y: d.y, width: d.width, height: d.height }));
            }
            (display_env, None)
        }
        CaptureMode::Region => {
            if let Some(r) = &config.capture.region {
                if let Some(g) = parse_region(r) {
                    return (display_env, Some(g));
                }
            }
            // no region specified: fall back to fullscreen
            (display_env, None)
        }
        CaptureMode::Application | CaptureMode::Applications => {
            // On X11 we can try to capture a specific window by geometry using xwininfo.
            // If a window target is known, resolve it; otherwise fall back to fullscreen.
            if let Some(target) = config.capture.app_target.as_ref().or_else(|| config.capture.app_targets.first()) {
                if let Some(g) = resolve_window_geometry(target) {
                    return (display_env, Some(g));
                }
            }
            (display_env, None)
        }
    }
}

fn parse_region(s: &str) -> Option<Geometry> {
    // Accept "x,y,w,h" or "WxH+X+Y"
    let s = s.trim();
    if s.contains(',') {
        let parts: Vec<&str> = s.split(',').map(|p| p.trim()).collect();
        if parts.len() == 4 {
            return Some(Geometry {
                x: parts[0].parse().ok()?,
                y: parts[1].parse().ok()?,
                width: parts[2].parse().ok()?,
                height: parts[3].parse().ok()?,
            });
        }
    }
    // WxH+X+Y
    if let Some((wh, rest)) = s.split_once('+') {
        if let Some((xy1, xy2)) = rest.split_once('+') {
            if let Some((w, h)) = wh.split_once('x') {
                return Some(Geometry {
                    x: xy1.parse().ok()?,
                    y: xy2.parse().ok()?,
                    width: w.parse().ok()?,
                    height: h.parse().ok()?,
                });
            }
        }
    }
    None
}

fn resolve_window_geometry(target: &str) -> Option<Geometry> {
    // Try xdotool to find window by name/class, then xwininfo for geometry.
    // This is best-effort X11 support.
    let win_id = find_window_id(target)?;
    let out = std::process::Command::new("xwininfo")
        .args(["-id", &win_id])
        .output()
        .ok()?;
    if !out.status.success() { return None; }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut x = 0i32; let mut y = 0i32; let mut w = 0u32; let mut h = 0u32;
    for line in text.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("Absolute upper-left X:") { x = v.trim().parse().ok()?; }
        else if let Some(v) = line.strip_prefix("Absolute upper-left Y:") { y = v.trim().parse().ok()?; }
        else if let Some(v) = line.strip_prefix("Width:") { w = v.trim().parse().ok()?; }
        else if let Some(v) = line.strip_prefix("Height:") { h = v.trim().parse().ok()?; }
    }
    if w == 0 || h == 0 { return None; }
    // Make even for encoders
    let w = w - (w % 2);
    let h = h - (h % 2);
    Some(Geometry { x, y, width: w, height: h })
}

fn find_window_id(target: &str) -> Option<String> {
    // If target looks like a hex window id, use it.
    if target.starts_with("0x") { return Some(target.to_string()); }
    // Try xdotool search
    for flag in ["--name", "--class"] {
        if let Ok(out) = std::process::Command::new("xdotool").args(["search", flag, target]).output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Some(id) = text.lines().last() {
                    let id = id.trim();
                    if !id.is_empty() {
                        // convert decimal to hex for xwininfo
                        if let Ok(n) = id.parse::<u64>() {
                            return Some(format!("0x{n:x}"));
                        }
                        return Some(id.to_string());
                    }
                }
            }
        }
    }
    None
}

fn build_video_filter(config: &AppConfig) -> Option<String> {
    let res = config.capture.resolution.trim().to_lowercase();
    if res.is_empty() || res == "source" || res == "native" {
        // still ensure even dimensions
        return Some("scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string());
    }
    // parse WxH
    if let Some((w, h)) = res.split_once('x') {
        if w.parse::<u32>().is_ok() && h.parse::<u32>().is_ok() {
            // scale to fit within box, preserve aspect, pad not needed; then ensure even.
            return Some(format!(
                "scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,scale=trunc(iw/2)*2:trunc(ih/2)*2"
            ));
        }
    }
    Some("scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string())
}

fn apply_encoding_args(args: &mut Vec<String>, config: &AppConfig, has_audio: bool) -> Result<()> {
    let format = config.capture.format.as_str();
    let encoder = resolve_encoder(&config.capture.encoder, format);
    let preset = config.capture.preset.as_str();
    let bitrate = config.capture.bitrate_kbps;

    match encoder.as_str() {
        "h264_vaapi" => {
            // VAAPI hardware encode. Needs a render device; use default.
            args.push("-vaapi_device".into()); args.push("/dev/dri/renderD128".into());
            // When using vaapi, filter must upload to vaapi. Simpler to do software scale then hwupload.
            // Replace existing -vf if present: we need to handle this carefully.
            // For simplicity, we use a safe software-then-upload chain.
            replace_or_append_vf(args, "format=nv12,hwupload");
            args.push("-c:v".into()); args.push("h264_vaapi".into());
            apply_bitrate(args, bitrate, preset, 6000);
            args.push("-qp".into()); args.push(quality_to_qp(preset).to_string());
        }
        "h264_nvenc" => {
            args.push("-c:v".into()); args.push("h264_nvenc".into());
            args.push("-preset".into()); args.push(nvenc_preset(preset).into());
            apply_bitrate(args, bitrate, preset, 6000);
        }
        "vp9" => {
            args.push("-c:v".into()); args.push("libvpx-vp9".into());
            args.push("-deadline".into()); args.push(if preset == "quality" { "good" } else { "realtime" }.into());
            args.push("-b:v".into()); args.push(format!("{}k", effective_bitrate(bitrate, preset, 5000)));
            args.push("-crf".into()); args.push(quality_to_crf(preset, true).to_string());
        }
        "av1" => {
            // Try libsvtav1, fallback libaom-av1; we pick libsvtav1 as default name.
            args.push("-c:v".into()); args.push("libsvtav1".into());
            args.push("-preset".into()); args.push(svt_preset(preset).to_string());
            args.push("-b:v".into()); args.push(format!("{}k", effective_bitrate(bitrate, preset, 5000)));
            args.push("-crf".into()); args.push(quality_to_crf(preset, true).to_string());
        }
        _ => {
            // h264 (libx264)
            args.push("-c:v".into()); args.push("libx264".into());
            args.push("-preset".into()); args.push(x264_preset(preset).into());
            if preset == "lossless" {
                args.push("-crf".into()); args.push("0".into());
            } else {
                args.push("-crf".into()); args.push(quality_to_crf(preset, false).to_string());
                args.push("-b:v".into()); args.push(format!("{}k", effective_bitrate(bitrate, preset, 6000)));
                args.push("-maxrate".into()); args.push(format!("{}k", effective_bitrate(bitrate, preset, 6000) * 2));
                args.push("-bufsize".into()); args.push(format!("{}k", effective_bitrate(bitrate, preset, 6000) * 2));
            }
        }
    }

    // Pixel format for broad compatibility
    if !args.iter().any(|a| a == "h264_vaapi") {
        args.push("-pix_fmt".into()); args.push("yuv420p".into());
    }

    if has_audio {
        match format {
            "webm" => {
                args.push("-c:a".into()); args.push("libopus".into());
            }
            _ => {
                args.push("-c:a".into()); args.push("aac".into());
            }
        }
        args.push("-b:a".into()); args.push("192k".into());
        args.push("-ar".into()); args.push("48000".into());
    }

    // Faststart for mp4
    if format == "mp4" {
        args.push("-movflags".into()); args.push("+faststart".into());
    }

    Ok(())
}

fn replace_or_append_vf(args: &mut Vec<String>, extra: &str) {
    if let Some(pos) = args.iter().position(|a| a == "-vf") {
        if let Some(val) = args.get_mut(pos + 1) {
            // keep scale but ensure format/hwupload
            if !val.contains("hwupload") {
                *val = format!("{},{}", val, extra);
            }
            return;
        }
    }
    args.push("-vf".into());
    args.push(extra.to_string());
}

fn resolve_encoder(requested: &str, format: &str) -> String {
    let requested = requested.trim().to_lowercase();
    if requested != "auto" && !requested.is_empty() {
        return requested;
    }
    // Auto-pick based on format and available encoders.
    match format {
        "webm" => "vp9".to_string(),
        _ => {
            // Prefer h264 for mp4/mkv; libx264 is the safe default.
            "h264".to_string()
        }
    }
}

fn x264_preset(preset: &str) -> String {
    match preset {
        "performance" => "veryfast",
        "quality" => "slow",
        "lossless" => "veryslow",
        _ => "medium", // balanced
    }.to_string()
}

fn nvenc_preset(preset: &str) -> String {
    match preset {
        "performance" => "p4",
        "quality" => "p7",
        "lossless" => "p7",
        _ => "p5",
    }.to_string()
}

fn svt_preset(preset: &str) -> u32 {
    match preset {
        "performance" => 12,
        "quality" => 4,
        "lossless" => 2,
        _ => 8,
    }
}

fn quality_to_crf(preset: &str, vp9_or_av1: bool) -> u32 {
    if vp9_or_av1 {
        match preset {
            "performance" => 38,
            "quality" => 24,
            "lossless" => 18,
            _ => 30,
        }
    } else {
        match preset {
            "performance" => 28,
            "quality" => 18,
            "lossless" => 0,
            _ => 23,
        }
    }
}

fn quality_to_qp(preset: &str) -> u32 {
    match preset {
        "performance" => 30,
        "quality" => 20,
        "lossless" => 0,
        _ => 24,
    }
}

fn effective_bitrate(configured: u32, preset: &str, default_kbps: u32) -> u32 {
    if configured > 0 {
        return configured;
    }
    match preset {
        "performance" => (default_kbps as f32 * 0.6) as u32,
        "quality" => (default_kbps as f32 * 1.5) as u32,
        "lossless" => default_kbps * 2,
        _ => default_kbps,
    }
}

fn apply_bitrate(args: &mut Vec<String>, configured: u32, preset: &str, default_kbps: u32) {
    let br = effective_bitrate(configured, preset, default_kbps);
    args.push("-b:v".into()); args.push(format!("{br}k"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;

    #[test]
    fn builds_basic_x11_plan() {
        // Force X11-like plan by setting DISPLAY; function checks session env but we can still call build_x11_video_input indirectly via build_ffmpeg_plan when X11.
        // This test only validates the plan builder works with defaults on this system.
        let mut cfg = AppConfig::default();
        cfg.capture.mode = CaptureMode::Fullscreen;
        cfg.capture.format = "mp4".into();
        cfg.capture.encoder = "h264".into();
        let out = PathBuf::from("/tmp/out.mp4");
        // build_ffmpeg_plan depends on session type; just ensure it returns a plan on this host.
        let plan = build_ffmpeg_plan(&cfg, None, &out).unwrap();
        assert_eq!(plan.program, "ffmpeg");
        assert!(plan.args.iter().any(|a| a == "-y"));
        assert!(plan.args.last().unwrap().ends_with("out.mp4"));
    }

    #[test]
    fn resolution_filter_is_present() {
        let mut cfg = AppConfig::default();
        cfg.capture.resolution = "1920x1080".into();
        let out = PathBuf::from("/tmp/out.mp4");
        let plan = build_ffmpeg_plan(&cfg, None, &out).unwrap();
        let vf_pos = plan.args.iter().position(|a| a == "-vf").unwrap();
        let vf = &plan.args[vf_pos + 1];
        assert!(vf.contains("1920:1080"));
    }

    #[test]
    fn webm_defaults_to_vp9() {
        let mut cfg = AppConfig::default();
        cfg.capture.format = "webm".into();
        cfg.capture.encoder = "auto".into();
        cfg.audio.system_audio = false;
        cfg.audio.microphone = false;
        let out = PathBuf::from("/tmp/out.webm");
        let plan = build_ffmpeg_plan(&cfg, None, &out).unwrap();
        assert!(plan.args.iter().any(|a| a == "libvpx-vp9"));
        // No audio inputs enabled, so no audio codec is required.
        assert!(!plan.args.iter().any(|a| a == "libopus"));
    }

    #[test]
    fn webm_with_audio_uses_opus() {
        let mut cfg = AppConfig::default();
        cfg.capture.format = "webm".into();
        cfg.capture.encoder = "auto".into();
        cfg.audio.system_audio = true;
        cfg.audio.system_source = "dummy.monitor".into();
        let out = PathBuf::from("/tmp/out.webm");
        let plan = build_ffmpeg_plan(&cfg, None, &out).unwrap();
        assert!(plan.args.iter().any(|a| a == "libvpx-vp9"));
        assert!(plan.args.iter().any(|a| a == "libopus"));
    }
}
