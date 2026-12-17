use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingState {
    Idle,
    Starting,
    Recording,
    Paused,
    Stopping,
    Failed,
}

impl RecordingState {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Starting | Self::Recording | Self::Paused | Self::Stopping)
    }

    pub fn can_start(self) -> bool {
        matches!(self, Self::Idle | Self::Failed)
    }

    pub fn can_pause(self) -> bool {
        matches!(self, Self::Recording)
    }

    pub fn can_resume(self) -> bool {
        matches!(self, Self::Paused)
    }

    pub fn can_stop(self) -> bool {
        matches!(self, Self::Recording | Self::Paused | Self::Starting)
    }
}

impl fmt::Display for RecordingState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Idle => "Idle",
            Self::Starting => "Starting",
            Self::Recording => "Recording",
            Self::Paused => "Paused",
            Self::Stopping => "Stopping",
            Self::Failed => "Failed",
        };
        f.write_str(s)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordingStatus {
    pub state: RecordingState,
    pub output_path: Option<String>,
    pub message: Option<String>,
    pub started_at_epoch_ms: Option<i64>,
    pub elapsed_seconds: u64,
    pub mode: String,
}

impl Default for RecordingStatus {
    fn default() -> Self {
        Self {
            state: RecordingState::Idle,
            output_path: None,
            message: None,
            started_at_epoch_ms: None,
            elapsed_seconds: 0,
            mode: String::new(),
        }
    }
}
