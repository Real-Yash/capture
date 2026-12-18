pub mod audio;
pub mod display;
pub mod ffmpeg;
pub mod portal;
pub mod state;

use crate::backend::ffmpeg::{FfmpegRecorder, ToggleResult};
use crate::backend::portal::PortalCapture;
use crate::backend::state::RecordingStatus;
use crate::config::AppConfig;
use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;

/// High-level recorder that selects the right backend for the current session.
pub struct RecorderManager {
    inner: Arc<Mutex<ManagerInner>>,
}

struct ManagerInner {
    recorder: FfmpegRecorder,
    portal_capture: Option<PortalCapture>,
}

impl Default for RecorderManager {
    fn default() -> Self {
        Self::new()
    }
}

impl RecorderManager {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(ManagerInner {
                recorder: FfmpegRecorder::new(),
                portal_capture: None,
            })),
        }
    }

    pub fn status(&self) -> RecordingStatus {
        let mut inner = self.inner.lock();
        let status = inner.recorder.status();
        if matches!(
            status.state,
            crate::backend::state::RecordingState::Idle
                | crate::backend::state::RecordingState::Failed
        ) {
            // Release any leftover portal session once recording is no longer active.
            inner.portal_capture = None;
        }
        status
    }

    pub fn start(&self, config: &AppConfig) -> Result<PathBuf> {
        let mut inner = self.inner.lock();
        if !inner.recorder.status().state.can_start() {
            return Err(anyhow!("cannot start while recorder is {}", inner.recorder.status().state));
        }

        let session = display::session_type();
        let mut portal_node = None;

        if session == display::SessionType::Wayland {
            // On Wayland, use the portal to get a PipeWire node.
            // This will show the native picker dialog.
            // We must drop the lock while waiting for user interaction? But we hold it.
            // To avoid blocking status reads too badly, we accept this (status will show Starting shortly).
            // Better: set starting state before. But recorder does it inside start.
            drop(inner);
            let portal = portal::request_screencast_blocking(&config.capture.mode, config.capture.show_cursor)?;
            portal_node = Some(portal.node_id);
            inner = self.inner.lock();
            // Re-check state
            if !inner.recorder.status().state.can_start() {
                return Err(anyhow!("recorder became busy while waiting for portal"));
            }
            inner.portal_capture = Some(portal);
        }

        let result = inner.recorder.start(config, portal_node);
        if result.is_err() {
            // drop portal capture on failure
            inner.portal_capture = None;
        }
        result
    }

    pub fn stop(&self) -> Result<Option<PathBuf>> {
        let mut inner = self.inner.lock();
        let res = inner.recorder.stop()?;
        // Release portal session after stop.
        inner.portal_capture = None;
        Ok(res)
    }

    pub fn pause(&self) -> Result<()> {
        self.inner.lock().recorder.pause()
    }

    pub fn resume(&self) -> Result<()> {
        self.inner.lock().recorder.resume()
    }

    pub fn toggle(&self, config: &AppConfig) -> Result<ToggleResult> {
        let state = self.status().state;
        if state.can_stop() {
            let path = self.stop()?;
            return Ok(ToggleResult::Stopped(path));
        }
        if state.can_start() {
            let path = self.start(config)?;
            return Ok(ToggleResult::Started(path));
        }
        Err(anyhow!("cannot toggle while state is {}", state))
    }
}
