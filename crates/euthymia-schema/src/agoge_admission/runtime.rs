//! Isolate the three reviewed files from the release directory before invoking PEFT.

use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

use crate::benchmark::{PinnedFile, check_digest, open_regular};

const MAX_BASE_CONFIG_BYTES: u64 = 1024 * 1024;

fn read_base_config(pin: PinnedFile<'_>) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open_regular(pin.path)
        .context("open base model config")?
        .take(MAX_BASE_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)
        .context("read base model config")?;
    ensure!(
        bytes.len() as u64 <= MAX_BASE_CONFIG_BYTES,
        "base model config exceeds 1 MiB"
    );
    check_digest("base model config", pin.sha256, &Sha256::digest(&bytes))?;
    Ok(bytes)
}

fn create_private(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn copy_adapter_file(source_dir: &Path, dest_dir: &Path, name: &str, size: u64) -> Result<()> {
    let source = open_regular(&source_dir.join(name))
        .with_context(|| format!("open runtime input {name}"))?;
    ensure!(
        source.metadata()?.len() == size,
        "{name} differs from its indexed size"
    );
    let mut dest = create_private(&dest_dir.join(name))?;
    let copied = io::copy(&mut source.take(size.saturating_add(1)), &mut dest)?;
    ensure!(copied == size, "{name} changed size while staging");
    Ok(())
}

pub(super) fn snapshot(
    base: PinnedFile<'_>,
    adapter_dir: &Path,
    files: [(&str, u64); 2],
) -> Result<TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("euthymia-adapter-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let dir = builder
        .tempdir()
        .context("create private runtime snapshot")?;
    let base_dir = dir.path().join("base");
    fs::create_dir(&base_dir)?;
    let config = read_base_config(base)?;
    create_private(&base_dir.join("config.json"))?.write_all(&config)?;
    // The parent verifier checks the resulting copies against the reviewed index.
    for (name, size) in files {
        copy_adapter_file(adapter_dir, dir.path(), name, size)?;
    }
    Ok(dir)
}

fn runtime_timeout() -> Result<Duration> {
    let Some(value) = env::var_os("EUTHYMIA_RUNTIME_TIMEOUT_SECS") else {
        return Ok(Duration::from_secs(600));
    };
    let secs = value
        .to_string_lossy()
        .parse::<std::num::NonZeroU64>()
        .context("EUTHYMIA_RUNTIME_TIMEOUT_SECS must be a positive integer")?;
    Ok(Duration::from_secs(secs.get()))
}

fn wait_for_runtime(child: &mut Child, timeout: Duration) -> Result<ExitStatus> {
    let started = Instant::now();
    let last_poll = loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if started.elapsed() < timeout => thread::sleep(Duration::from_millis(25)),
            result => break result,
        }
    };
    stop_and_reap(child)?;
    last_poll.context("poll CPU adapter runtime")?;
    anyhow::bail!("CPU adapter runtime timed out");
}

fn stop_and_reap(child: &mut Child) -> Result<()> {
    // The child may have exited between the last poll and the kill.
    if let Err(error) = child.kill()
        && child.try_wait()?.is_none()
    {
        return Err(error).context("stop CPU adapter runtime");
    }
    child.wait().context("reap CPU adapter runtime")?;
    Ok(())
}

pub(super) fn load(dir: &Path) -> Result<()> {
    let timeout = runtime_timeout()?;
    let verdict_path = dir.join("runtime-verdict.txt");
    create_private(&verdict_path)?;
    let python = env::var_os("EUTHYMIA_RUNTIME_PYTHON").unwrap_or_else(|| "python".into());
    let mut child = Command::new(python)
        .args(["-I", "-B", "-c", include_str!("runtime.py")])
        .arg(dir)
        .env("HF_HUB_OFFLINE", "1")
        .env("HF_HOME", dir.join("hf"))
        .env("HF_HUB_CACHE", dir.join("hf/hub"))
        .env("HF_HUB_DISABLE_TELEMETRY", "1")
        .env("CUDA_VISIBLE_DEVICES", "-1")
        .env("ACCELERATE_USE_CPU", "true")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("start offline CPU runtime (EUTHYMIA_RUNTIME_PYTHON)")?;
    let status = wait_for_runtime(&mut child, timeout)?;
    check_verdict(status, &verdict_path)
}

// Only the helper's verdict crosses the process boundary. Library logs are discarded.
fn check_verdict(status: ExitStatus, path: &Path) -> Result<()> {
    let mut verdict = String::new();
    open_regular(path)?
        .take(1025)
        .read_to_string(&mut verdict)?;
    ensure!(verdict.len() <= 1024, "invalid CPU runtime verdict");
    if !status.success() {
        ensure!(
            !verdict.is_empty(),
            "CPU runtime failed; check Python dependencies and available memory"
        );
        anyhow::bail!("CPU adapter runtime failed: {verdict}");
    }
    ensure!(
        verdict == "adapter verified",
        "CPU runtime did not confirm the adapter load"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kills_and_reaps_a_stalled_runtime() {
        #[cfg(windows)]
        let mut child = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Start-Sleep -Seconds 30",
            ])
            .spawn()
            .unwrap();
        #[cfg(not(windows))]
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let error = wait_for_runtime(&mut child, Duration::from_millis(100)).unwrap_err();
        assert!(error.to_string().contains("timed out"));
        assert!(child.try_wait().unwrap().is_some());
    }
}
