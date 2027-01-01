//! Isolate the three reviewed files from the release directory before invoking PEFT.

use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    process::Command,
};

use anyhow::{Context, Result, ensure};
use tempfile::TempDir;

use crate::benchmark::{PinnedFile, open_regular, read_pinned_artifact};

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
    let config = read_pinned_artifact("base model config", base)?;
    create_private(&base_dir.join("config.json"))?.write_all(&config)?;
    // The parent verifier checks the resulting copies against the reviewed index.
    for (name, size) in files {
        copy_adapter_file(adapter_dir, dir.path(), name, size)?;
    }
    Ok(dir)
}

pub(super) fn load(dir: &Path) -> Result<()> {
    let python = env::var_os("EUTHYMIA_RUNTIME_PYTHON").unwrap_or_else(|| "python".into());
    let output = Command::new(python)
        .args(["-I", "-B", "-c", include_str!("runtime.py")])
        .arg(dir)
        .env("HF_HUB_OFFLINE", "1")
        .env("HF_HOME", dir.join("hf"))
        .env("HF_HUB_CACHE", dir.join("hf/hub"))
        .env("HF_HUB_DISABLE_TELEMETRY", "1")
        .env("CUDA_VISIBLE_DEVICES", "-1")
        .env("ACCELERATE_USE_CPU", "true")
        .output()
        .context("start offline CPU runtime (EUTHYMIA_RUNTIME_PYTHON)")?;
    if !output.status.success() {
        // Third-party tracebacks and warnings can contain release metadata.
        let stderr = String::from_utf8_lossy(&output.stderr);
        let diagnostic = stderr
            .lines()
            .last()
            .and_then(|line| line.strip_prefix("Euthymia: "))
            .unwrap_or("check the local CPU Python dependencies and available memory");
        anyhow::bail!("CPU adapter runtime failed: {diagnostic}");
    }
    ensure!(
        output.stdout.trim_ascii() == b"adapter verified",
        "CPU runtime did not confirm the adapter load"
    );
    Ok(())
}
