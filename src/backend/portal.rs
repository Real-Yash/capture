use anyhow::{anyhow, Context, Result};
use crate::config::CaptureMode;
use std::sync::mpsc;

/// Result of a portal screencast request.
#[derive(Debug)]
pub struct PortalCapture {
    /// PipeWire node ID to feed to ffmpeg.
    pub node_id: u32,
    /// Hold this guard; dropping it closes the portal session.
    _guard: PortalSessionGuard,
}

#[derive(Debug)]
struct PortalSessionGuard {
    stop_tx: Option<mpsc::Sender<()>>,
}

impl Drop for PortalSessionGuard {
    fn drop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
    }
}

/// Request a screencast via xdg-desktop-portal and return the PipeWire node id.
/// This opens the desktop's native picker UI, which is the correct Wayland-native
/// way to select screens/windows. The `mode` is mapped to portal source types.
///
/// The returned `PortalCapture` keeps the portal session alive; hold it until recording stops.
pub fn request_screencast_blocking(mode: &CaptureMode, show_cursor: bool) -> Result<PortalCapture> {
    let (result_tx, result_rx) = mpsc::channel::<Result<(u32, mpsc::Sender<()>)>>();
    let mode = mode.clone();
    let show_cursor = show_cursor;

    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(rt) => rt,
            Err(e) => {
                let _ = result_tx.send(Err(anyhow!("failed to create tokio runtime: {e}")));
                return;
            }
        };

        rt.block_on(async move {
            use ashpd::desktop::screencast::{CursorMode, Screencast, SourceType};
            use ashpd::desktop::PersistMode;

            let res: Result<()> = async {
                let screencast = Screencast::new().await.context("failed to connect to screencast portal")?;
                let session = screencast.create_session().await.context("failed to create portal session")?;

                let source_type = match mode {
                    CaptureMode::Application | CaptureMode::Applications => SourceType::Window | SourceType::Monitor,
                    CaptureMode::Region => SourceType::Monitor.into(),
                    CaptureMode::Fullscreen | CaptureMode::AllDisplays | CaptureMode::Display | CaptureMode::Workspace => {
                        SourceType::Monitor.into()
                    }
                };

                let multiple = matches!(mode, CaptureMode::AllDisplays | CaptureMode::Applications);
                let cursor_mode = if show_cursor { CursorMode::Embedded } else { CursorMode::Hidden };

                screencast
                    .select_sources(&session, cursor_mode, source_type, multiple, None, PersistMode::DoNot)
                    .await
                    .context("failed to select portal sources")?;

                let response = screencast
                    .start(&session, None)
                    .await
                    .context("failed to start portal screencast (was the dialog cancelled?)")?
                    .response()
                    .context("portal screencast start rejected")?;

                let streams = response.streams();
                let stream = streams.first().ok_or_else(|| anyhow!("portal returned no streams (nothing was selected)"))?;
                let node_id = stream.pipe_wire_node_id();

                let (stop_tx, stop_rx) = mpsc::channel::<()>();
                let _ = result_tx.send(Ok((node_id, stop_tx)));

                // Keep session alive until stop requested.
                let _keep_screencast = screencast;
                let _keep_session = session;
                let _ = tokio::task::spawn_blocking(move || stop_rx.recv()).await;
                Ok(())
            }.await;

            if let Err(e) = res {
                // Only send error if we haven't already sent success.
                let _ = result_tx.send(Err(e));
            }
        });
    });

    let (node_id, stop_tx) = result_rx
        .recv()
        .context("portal request thread exited unexpectedly")??;

    Ok(PortalCapture {
        node_id,
        _guard: PortalSessionGuard {
            stop_tx: Some(stop_tx),
        },
    })
}


