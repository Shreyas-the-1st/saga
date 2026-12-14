use anyhow::{anyhow, Context, Result};
use otx_core::{SponsorSegment, StreamManifest};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

pub struct MpvController {
    socket_path: PathBuf,
    child: Mutex<Option<Child>>,
}

impl MpvController {
    pub fn new(instance_id: &str) -> Self {
        let mut socket_path = std::env::temp_dir();
        socket_path.push(format!("opentubex-mpv-{instance_id}.sock"));
        Self {
            socket_path,
            child: Mutex::new(None),
        }
    }

    /// Launches mpv with VA-API/auto hardware decoding, separate DASH audio track,
    /// and a background watcher that auto-skips SponsorBlock segments.
    pub async fn play(
        self: &Arc<Self>,
        manifest: &StreamManifest,
        segments: Vec<SponsorSegment>,
        audio_only: bool,
    ) -> Result<()> {
        self.stop().await?;

        let _ = std::fs::remove_file(&self.socket_path);

        let primary_url = if audio_only {
            manifest
                .audio_url
                .as_deref()
                .or(manifest.muxed_url.as_deref())
                .ok_or_else(|| anyhow!("no audio stream available"))?
        } else {
            manifest
                .video_url
                .as_deref()
                .or(manifest.muxed_url.as_deref())
                .ok_or_else(|| anyhow!("no video stream available"))?
        };

        let mut cmd = Command::new("mpv");
        cmd.arg("--hwdec=auto-safe")
            .arg("--force-window=immediate")
            .arg(format!("--title={} - OpenTubeX", manifest.title))
            .arg(format!("--input-ipc-server={}", self.socket_path.display()));

        if audio_only {
            cmd.arg("--vid=no");
        } else if let (Some(_), Some(audio)) = (&manifest.video_url, &manifest.audio_url) {
            cmd.arg(format!("--audio-file={audio}"));
        }

        cmd.arg(primary_url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let child = cmd.spawn().context("failed to spawn mpv process")?;
        *self.child.lock().await = Some(child);

        // Wait briefly for mpv to create the Unix IPC socket
        for _ in 0..30 {
            if self.socket_path.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        if !segments.is_empty() {
            let controller = Arc::clone(self);
            tokio::spawn(async move {
                let _ = controller.run_sponsorblock_loop(segments).await;
            });
        }

        Ok(())
    }

    async fn send_ipc(&self, payload: Value) -> Result<Value> {
        let mut stream = UnixStream::connect(&self.socket_path)
            .await
            .context("failed to connect to mpv IPC socket")?;

        let mut line = serde_json::to_string(&payload)?;
        line.push('\n');
        stream.write_all(line.as_bytes()).await?;

        let mut reader = BufReader::new(stream);
        let mut resp_line = String::new();
        reader.read_line(&mut resp_line).await?;
        Ok(serde_json::from_str(&resp_line).unwrap_or(Value::Null))
    }

    async fn run_sponsorblock_loop(&self, segments: Vec<SponsorSegment>) -> Result<()> {
        loop {
            tokio::time::sleep(Duration::from_millis(350)).await;
            let resp = self
                .send_ipc(json!({ "command": ["get_property", "time-pos"] }))
                .await?;

            let Some(pos) = resp.get("data").and_then(|v| v.as_f64()) else {
                break;
            };

            for seg in &segments {
                if pos >= seg.start_secs && pos < (seg.end_secs - 0.25) {
                    let _ = self
                        .send_ipc(json!({ "command": ["seek", seg.end_secs, "absolute"] }))
                        .await;
                    break;
                }
            }
        }
        Ok(())
    }

    pub async fn toggle_pause(&self) -> Result<()> {
        self.send_ipc(json!({ "command": ["cycle", "pause"] }))
            .await?;
        Ok(())
    }

    pub async fn stop(&self) -> Result<()> {
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        let _ = std::fs::remove_file(&self.socket_path);
        Ok(())
    }
}
