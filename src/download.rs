use anyhow::{anyhow, Context, Result};
use std::path::PathBuf;
use std::process::Command;
use uuid::Uuid;

pub struct DownloadOutcome {
    pub file_path: PathBuf,
    pub title: String,
    pub artist: String,
}

pub fn download_youtube_audio(
    url: &str,
    username: Option<&str>,
    password: Option<&str>,
) -> Result<DownloadOutcome> {
    // Per-request temp dir avoids collisions between concurrent downloads.
    let dir = std::env::temp_dir().join(format!("wavelen_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).context("create temp dir")?;

    let output_template = dir.join("%(id)s.%(ext)s");

    let mut cmd = Command::new("yt-dlp");
    cmd.arg("-x")
        .arg("--audio-format")
        .arg("mp3")
        .arg("--embed-thumbnail")
        .arg("--add-metadata")
        .arg("--no-playlist")
        .arg("-o")
        .arg(&output_template)
        .arg(url);

    if let (Some(u), Some(p)) = (username, password) {
        cmd.arg("--username").arg(u).arg("--password").arg(p);
    }

    // Use `--print` to reliably capture title & uploader, and `--no-simulate`
    // isn't needed since we're actually downloading.
    // Instead, run yt-dlp with --print after download via a second call would
    // be wasteful; parse from output is unreliable, so we just derive from filename.
    let output = cmd
        .output()
        .context("failed to execute yt-dlp (is it installed?)")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!("yt-dlp failed: {stderr}"));
    }

    // Find generated mp3
    let mut mp3_path: Option<PathBuf> = None;
    for entry in std::fs::read_dir(&dir).context("read temp dir")? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) == Some("mp3") {
            mp3_path = Some(path);
            break;
        }
    }

    let file_path = mp3_path.ok_or_else(|| anyhow!("no mp3 produced"))?;

    // Derive title from filename (video id); artist placeholder.
    let title = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("audio")
        .to_string();
    let artist = "YouTube".to_string();

    Ok(DownloadOutcome {
        file_path,
        title,
        artist,
    })
}
