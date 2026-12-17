use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub capture: CaptureConfig,
    pub audio: AudioConfig,
    pub output: OutputConfig,
    pub shortcuts: ShortcutConfig,
    pub ui: UiConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            capture: CaptureConfig::default(),
            audio: AudioConfig::default(),
            output: OutputConfig::default(),
            shortcuts: ShortcutConfig::default(),
            ui: UiConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    Fullscreen,
    AllDisplays,
    Display,
    Region,
    Workspace,
    Application,
    Applications,
}

impl Default for CaptureMode {
    fn default() -> Self {
        Self::Fullscreen
    }
}

impl CaptureMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Fullscreen => "Fullscreen (current)",
            Self::AllDisplays => "All displays",
            Self::Display => "Single display",
            Self::Region => "Selected region",
            Self::Workspace => "Entire workspace",
            Self::Application => "Single application",
            Self::Applications => "Multiple applications",
        }
    }

    pub fn all() -> &'static [CaptureMode] {
        &[
            Self::Fullscreen,
            Self::AllDisplays,
            Self::Display,
            Self::Region,
            Self::Workspace,
            Self::Application,
            Self::Applications,
        ]
    }
}

impl std::fmt::Display for CaptureMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureConfig {
    pub mode: CaptureMode,
    /// Target display name/index for Single display mode (e.g. "DP-1" or "0").
    pub display_target: Option<String>,
    /// Region as "x,y,w,h" for X11/manual region mode.
    pub region: Option<String>,
    /// Window/app id or title hint for single application mode.
    pub app_target: Option<String>,
    /// Multiple app targets (names/ids) for multi-app mode.
    pub app_targets: Vec<String>,
    pub show_cursor: bool,
    /// Framerate.
    pub fps: u32,
    /// Resolution: "source", "3840x2160", "2560x1440", "1920x1080", "1280x720", or custom.
    pub resolution: String,
    /// Encoder: "auto", "h264", "h264_vaapi", "h264_nvenc", "vp9", "av1"
    pub encoder: String,
    /// Quality preset: "performance", "balanced", "quality", "lossless"
    pub preset: String,
    /// Bitrate in kbps (0 = auto based on preset/resolution).
    pub bitrate_kbps: u32,
    /// Container/format: "mp4", "mkv", "webm"
    pub format: String,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            mode: CaptureMode::Fullscreen,
            display_target: None,
            region: None,
            app_target: None,
            app_targets: Vec::new(),
            show_cursor: true,
            fps: 30,
            resolution: "source".to_string(),
            encoder: "auto".to_string(),
            preset: "balanced".to_string(),
            bitrate_kbps: 0,
            format: "mp4".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    pub system_audio: bool,
    pub microphone: bool,
    /// PipeWire/Pulse source name for system monitor. "auto" picks default monitor.
    pub system_source: String,
    /// PipeWire/Pulse source name for mic. "auto" picks default source.
    pub mic_source: String,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            system_audio: false,
            microphone: false,
            system_source: "auto".to_string(),
            mic_source: "auto".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputConfig {
    pub directory: String,
    pub filename_pattern: String,
}

impl Default for OutputConfig {
    fn default() -> Self {
        let dir = directories::UserDirs::new()
            .and_then(|u| u.video_dir().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| {
                let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
                PathBuf::from(home).join("Videos")
            });
        Self {
            directory: dir.to_string_lossy().to_string(),
            filename_pattern: "capture-%Y%m%d-%H%M%S".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutConfig {
    /// Global shortcut bindings (used by built-in shortcut listener / portal).
    /// Format: "Ctrl+Alt+R" style strings.
    pub toggle_record: String,
    pub start_record: String,
    pub stop_record: String,
    pub pause_record: String,
    pub resume_record: String,
    pub open_ui: String,
}

impl Default for ShortcutConfig {
    fn default() -> Self {
        Self {
            toggle_record: "Ctrl+Alt+R".to_string(),
            start_record: "Ctrl+Alt+Shift+R".to_string(),
            stop_record: "Ctrl+Alt+S".to_string(),
            pause_record: "Ctrl+Alt+P".to_string(),
            resume_record: "Ctrl+Alt+Shift+P".to_string(),
            open_ui: "Ctrl+Alt+C".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub start_minimized: bool,
    pub show_notifications: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            start_minimized: false,
            show_notifications: true,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> Result<PathBuf> {
        let dirs = ProjectDirs::from("dev", "capture", "capture")
            .context("could not determine config directory")?;
        Ok(dirs.config_dir().join("config.toml"))
    }

    pub fn load() -> Result<Self> {
        let path = Self::config_path()?;
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(&path)
            .with_context(|| format!("failed to read config {}", path.display()))?;
        let cfg: Self = toml::from_str(&text)
            .with_context(|| format!("failed to parse config {}", path.display()))?;
        Ok(cfg)
    }

    pub fn save(&self) -> Result<PathBuf> {
        let path = Self::config_path()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create config dir {}", parent.display()))?;
        }
        let text = toml::to_string_pretty(self).context("failed to serialize config")?;
        fs::write(&path, text).with_context(|| format!("failed to write {}", path.display()))?;
        Ok(path)
    }

    pub fn output_dir(&self) -> PathBuf {
        let p = shellexpand_tilde(&self.output.directory);
        PathBuf::from(p)
    }

    pub fn resolve_output_path(&self) -> Result<PathBuf> {
        let dir = self.output_dir();
        fs::create_dir_all(&dir)
            .with_context(|| format!("failed to create output dir {}", dir.display()))?;
        let stamp = chrono::Local::now().format(&self.output.filename_pattern).to_string();
        let ext = match self.capture.format.as_str() {
            "mkv" => "mkv",
            "webm" => "webm",
            _ => "mp4",
        };
        let mut name = stamp;
        if !name.to_lowercase().ends_with(&format!(".{ext}")) {
            name.push('.');
            name.push_str(ext);
        }
        Ok(unique_path(dir.join(name)))
    }
}

fn unique_path(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("capture").to_string();
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("mp4").to_string();
    let parent = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    for i in 1..1000 {
        let candidate = parent.join(format!("{stem}-{i}.{ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{stem}-final.{ext}"))
}

fn shellexpand_tilde(s: &str) -> String {
    if s == "~" {
        if let Ok(home) = std::env::var("HOME") {
            return home;
        }
    }
    if let Some(rest) = s.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{home}/{rest}");
        }
    }
    s.to_string()
}

pub fn ensure_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_has_expected_values() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.capture.mode, CaptureMode::Fullscreen);
        assert_eq!(cfg.capture.fps, 30);
        assert_eq!(cfg.capture.resolution, "source");
        assert_eq!(cfg.capture.encoder, "auto");
        assert_eq!(cfg.capture.preset, "balanced");
        assert_eq!(cfg.capture.format, "mp4");
        assert!(!cfg.audio.system_audio);
        assert!(!cfg.audio.microphone);
        assert_eq!(cfg.shortcuts.toggle_record, "Ctrl+Alt+R");
    }

    #[test]
    fn config_roundtrip_toml() {
        let cfg = AppConfig::default();
        let text = toml::to_string_pretty(&cfg).unwrap();
        let parsed: AppConfig = toml::from_str(&text).unwrap();
        assert_eq!(parsed.capture.fps, cfg.capture.fps);
        assert_eq!(parsed.capture.mode, cfg.capture.mode);
        assert_eq!(parsed.output.filename_pattern, cfg.output.filename_pattern);
        assert_eq!(parsed.shortcuts.stop_record, cfg.shortcuts.stop_record);
    }

    #[test]
    fn mode_labels_are_human_readable() {
        assert_eq!(CaptureMode::Region.label(), "Selected region");
        assert_eq!(CaptureMode::Applications.label(), "Multiple applications");
    }
}
