mod backend;
mod config;
mod control;
mod shortcuts;
mod ui;

use anyhow::{anyhow, Context, Result};
use backend::display::{self, SessionType};
use backend::ffmpeg::ToggleResult;
use backend::RecorderManager;
use clap::{Parser, Subcommand, ValueEnum};
use config::{AppConfig, CaptureMode};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser, Debug)]
#[command(name = "capture")]
#[command(about = "Linux-native, keyboard-first screen recorder", long_about = None, version)]
struct Cli {
    /// Path to config file (defaults to XDG config location)
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Launch the graphical UI (default when no command is given)
    Ui,
    /// Start a recording
    Start {
        /// Capture mode
        #[arg(long, value_enum)]
        mode: Option<ModeArg>,
        /// Target display name/index for display mode
        #[arg(long)]
        display: Option<String>,
        /// Region as x,y,w,h (X11)
        #[arg(long)]
        region: Option<String>,
        /// App/window target (name, class, or 0x... id; X11)
        #[arg(long)]
        app: Option<String>,
        /// Output file path (overrides config directory/pattern)
        #[arg(long)]
        output: Option<PathBuf>,
        /// Framerate
        #[arg(long)]
        fps: Option<u32>,
        /// Resolution (source, 1920x1080, 2560x1440, 3840x2160)
        #[arg(long)]
        resolution: Option<String>,
        /// Encoder (auto, h264, h264_vaapi, h264_nvenc, vp9, av1)
        #[arg(long)]
        encoder: Option<String>,
        /// Preset (performance, balanced, quality, lossless)
        #[arg(long)]
        preset: Option<String>,
        /// Bitrate in kbps (0 = auto)
        #[arg(long)]
        bitrate: Option<u32>,
        /// Format/container (mp4, mkv, webm)
        #[arg(long)]
        format: Option<String>,
        /// Enable system audio
        #[arg(long)]
        system_audio: Option<bool>,
        /// Enable microphone
        #[arg(long)]
        mic: Option<bool>,
    },
    /// Stop the active recording
    Stop,
    /// Toggle recording (start if idle, stop if active)
    Toggle,
    /// Pause the active recording
    Pause,
    /// Resume a paused recording
    Resume,
    /// Show recorder status
    Status,
    /// List available displays and audio sources
    Devices,
    /// Show or manage configuration
    Config {
        #[command(subcommand)]
        command: Option<ConfigCommand>,
    },
    /// Print a sample config TOML
    PrintConfig,
    /// Run a quick environment diagnostic
    Doctor,
    /// Run headless daemon with control socket (for keyboard/WM shortcut control)
    Daemon,
}

#[derive(Subcommand, Debug)]
enum ConfigCommand {
    /// Show the effective config
    Show,
    /// Print config file path
    Path,
    /// Write default config to disk
    Init,
}

#[derive(Clone, Debug, ValueEnum)]
enum ModeArg {
    Fullscreen,
    AllDisplays,
    Display,
    Region,
    Workspace,
    Application,
    Applications,
}

impl From<ModeArg> for CaptureMode {
    fn from(m: ModeArg) -> Self {
        match m {
            ModeArg::Fullscreen => CaptureMode::Fullscreen,
            ModeArg::AllDisplays => CaptureMode::AllDisplays,
            ModeArg::Display => CaptureMode::Display,
            ModeArg::Region => CaptureMode::Region,
            ModeArg::Workspace => CaptureMode::Workspace,
            ModeArg::Application => CaptureMode::Application,
            ModeArg::Applications => CaptureMode::Applications,
        }
    }
}

fn load_config(path: &Option<PathBuf>) -> Result<AppConfig> {
    if let Some(p) = path {
        let text = std::fs::read_to_string(p).with_context(|| format!("failed to read config {}", p.display()))?;
        let cfg: AppConfig = toml::from_str(&text).with_context(|| format!("failed to parse config {}", p.display()))?;
        return Ok(cfg);
    }
    AppConfig::load()
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_target(false)
        .init();

    let cli = Cli::parse();
    let mut config = load_config(&cli.config)?;

    match cli.command.unwrap_or(Commands::Ui) {
        Commands::Ui => {
            ui::run(config)?;
        }
        Commands::Start { mode, display, region, app, output, fps, resolution, encoder, preset, bitrate, format, system_audio, mic } => {
            apply_overrides(&mut config, mode, display, region, app, fps, resolution, encoder, preset, bitrate, format, system_audio, mic);
            if let Some(out) = output {
                if let Some(parent) = out.parent() {
                    if !parent.as_os_str().is_empty() {
                        config.output.directory = parent.to_string_lossy().to_string();
                    }
                }
                if let Some(name) = out.file_name() {
                    config.output.filename_pattern = name.to_string_lossy().to_string();
                }
            }
            let manager = RecorderManager::new();
            let path = manager.start(&config)?;
            println!("Recording started");
            println!("Output: {}", path.display());
            println!("Mode: {}", config.capture.mode.label());
            println!("Session: {}", display::session_type());
            // Keep process alive? No - start command should launch and exit; but our recorder holds child.
            // For CLI start we need to keep running until stopped via signal or another command.
            // Simplest: wait for Ctrl+C then stop.
            println!("Press Ctrl+C to stop.");
            wait_for_ctrl_c();
            let stopped = manager.stop()?;
            if let Some(p) = stopped {
                println!("Saved: {}", p.display());
            }
        }
        Commands::Stop => {
            // In a stateless CLI invocation we can't stop a previous process's recorder.
            // But we support a PID-file based control mode for keyboard-first usage.
            control_via_pidfile("stop")?;
        }
        Commands::Toggle => {
            control_via_pidfile("toggle")?;
        }
        Commands::Pause => {
            control_via_pidfile("pause")?;
        }
        Commands::Resume => {
            control_via_pidfile("resume")?;
        }
        Commands::Status => {
            control_via_pidfile("status")?;
        }
        Commands::Devices => {
            print_devices();
        }
        Commands::Config { command } => match command.unwrap_or(ConfigCommand::Show) {
            ConfigCommand::Show => {
                println!("{}", toml::to_string_pretty(&config)?);
            }
            ConfigCommand::Path => {
                let path = AppConfig::config_path()?;
                println!("{}", path.display());
            }
            ConfigCommand::Init => {
                let path = config.save()?;
                println!("Wrote config to {}", path.display());
            }
        },
        Commands::PrintConfig => {
            println!("{}", toml::to_string_pretty(&config)?);
        }
        Commands::Doctor => {
            run_doctor(&config);
        }
        Commands::Daemon => {
            run_daemon(config)?;
        }
    }

    Ok(())
}

fn apply_overrides(
    config: &mut AppConfig,
    mode: Option<ModeArg>,
    display_target: Option<String>,
    region: Option<String>,
    app: Option<String>,
    fps: Option<u32>,
    resolution: Option<String>,
    encoder: Option<String>,
    preset: Option<String>,
    bitrate: Option<u32>,
    format: Option<String>,
    system_audio: Option<bool>,
    mic: Option<bool>,
) {
    if let Some(m) = mode { config.capture.mode = m.into(); }
    if let Some(d) = display_target { config.capture.display_target = Some(d); }
    if let Some(r) = region { config.capture.region = Some(r); config.capture.mode = CaptureMode::Region; }
    if let Some(a) = app { config.capture.app_target = Some(a); }
    if let Some(f) = fps { config.capture.fps = f; }
    if let Some(r) = resolution { config.capture.resolution = r; }
    if let Some(e) = encoder { config.capture.encoder = e; }
    if let Some(p) = preset { config.capture.preset = p; }
    if let Some(b) = bitrate { config.capture.bitrate_kbps = b; }
    if let Some(f) = format { config.capture.format = f; }
    if let Some(s) = system_audio { config.audio.system_audio = s; }
    if let Some(m) = mic { config.audio.microphone = m; }
}

fn wait_for_ctrl_c() {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let tx2 = tx.clone();
    let _ = std::thread::spawn(move || {
        // Simple blocking wait for SIGINT/SIGTERM using signal-hook iterator.
        let mut signals = signal_hook::iterator::Signals::new([
            signal_hook::consts::signal::SIGINT,
            signal_hook::consts::signal::SIGTERM,
        ]).expect("failed to register signals");
        if signals.forever().next().is_some() {
            let _ = tx2.send(());
        }
    });
    let _ = rx.recv();
}

fn control_via_pidfile(cmd: &str) -> Result<()> {
    let sock = control::control_socket_path();
    if !sock.exists() {
        match cmd {
            "status" => {
                println!("state: idle");
                println!("message: no active capture daemon (start the UI or run `capture daemon`)");
                return Ok(());
            }
            _ => {
                return Err(anyhow!(
                    "No active capture daemon found at {}. Start the UI (`capture ui`) or run `capture daemon` to enable keyboard/CLI control.",
                    sock.display()
                ));
            }
        }
    }
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    let mut stream = UnixStream::connect(&sock).with_context(|| format!("failed to connect to {}", sock.display()))?;
    stream.write_all(format!("{cmd}\n").as_bytes())?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    print!("{line}");
    Ok(())
}

fn run_daemon(config: AppConfig) -> Result<()> {
    let manager = Arc::new(RecorderManager::new());
    let config = Arc::new(parking_lot::Mutex::new(config));
    control::start_control_server(manager.clone(), config.clone())?;
    // Start global shortcut listener (reads configured shortcuts; X11 grab / best-effort).
    if let Err(e) = shortcuts::start_x11_listener(manager.clone(), config.clone()) {
        tracing::warn!("global shortcut listener not started: {e}");
    }
    {
        let cfg = config.lock();
        println!("capture daemon running");
        println!("control socket: {}", control::control_socket_path().display());
        println!("global shortcuts (configured): toggle={}, start={}, stop={}, pause={}, resume={}, open_ui={}",
            cfg.shortcuts.toggle_record, cfg.shortcuts.start_record, cfg.shortcuts.stop_record,
            cfg.shortcuts.pause_record, cfg.shortcuts.resume_record, cfg.shortcuts.open_ui);
    }
    println!("Use: capture toggle|start|stop|pause|resume|status");
    wait_for_ctrl_c();
    // best-effort stop on exit
    let _ = manager.stop();
    let sock = control::control_socket_path();
    let _ = std::fs::remove_file(sock);
    Ok(())
}

fn print_devices() {
    println!("Session: {}", display::session_type());
    println!();
    println!("Displays:");
    let displays = display::list_displays();
    if displays.is_empty() {
        println!("  (none detected)");
    }
    for d in &displays {
        println!("  - {}", d.label());
    }
    println!();
    println!("Audio sources:");
    match backend::audio::list_sources() {
        Ok(sources) => {
            if sources.is_empty() {
                println!("  (none detected / pactl unavailable)");
            }
            for s in sources {
                let kind = if s.is_monitor { "monitor" } else { "input" };
                println!("  - [{}] {} ({})", kind, s.name, s.description);
            }
        }
        Err(e) => println!("  error: {e}"),
    }
    println!();
    println!("Default system monitor: {}", backend::audio::default_system_monitor().unwrap_or_else(|| "(not found)".into()));
    println!("Default microphone:    {}", backend::audio::default_microphone().unwrap_or_else(|| "(not found)".into()));
}

fn run_doctor(config: &AppConfig) {
    println!("Capture doctor");
    println!("==============");
    println!("Session type: {}", display::session_type());
    println!("Config path:  {}", AppConfig::config_path().map(|p| p.display().to_string()).unwrap_or_else(|e| e.to_string()));
    println!();
    for tool in ["ffmpeg", "ffprobe", "pactl", "pw-cli", "xdg-desktop-portal", "slurp", "grim", "xdotool", "xwininfo"] {
        let found = which::which(tool).ok();
        match found {
            Some(p) => println!("[ok]   {:<20} {}", tool, p.display()),
            None => println!("[miss] {:<20} not found in PATH", tool),
        }
    }
    println!();
    println!("Capture mode: {}", config.capture.mode.label());
    println!("Encoder:      {}", config.capture.encoder);
    println!("Format:       {}", config.capture.format);
    println!("Resolution:   {}", config.capture.resolution);
    println!("FPS:          {}", config.capture.fps);
    println!("System audio: {}", config.audio.system_audio);
    println!("Microphone:   {}", config.audio.microphone);
    println!("Output dir:   {}", config.output_dir().display());
    println!();
    let session = display::session_type();
    match session {
        SessionType::Wayland => {
            println!("Wayland notes:");
            println!("- Screen/window selection uses xdg-desktop-portal (native picker).");
            println!("- ffmpeg pipewire capture is used for the selected source.");
            println!("- For global shortcuts, bind WM/DE shortcuts to `capture toggle|start|stop|pause|resume` or use the UI.");
        }
        SessionType::X11 => {
            println!("X11 notes:");
            println!("- Capture uses ffmpeg x11grab.");
            println!("- Region capture accepts --region x,y,w,h.");
            println!("- Window capture can target --app <name/class/0xid> (best-effort via xdotool/xwininfo).");
        }
        SessionType::Unknown => {
            println!("Warning: could not detect session type; will attempt X11-style capture.");
        }
    }
}
