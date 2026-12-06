//! Bounded Git child lifetime, including transport helpers on Unix.
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::process::Command;

pub(super) async fn pull(directory: &Path) -> Result<()> {
    let mut command = Command::new("git");
    command
        .args(["-C", &directory.to_string_lossy(), "pull", "--ff-only"])
        .env("GIT_TERMINAL_PROMPT", "0");
    let output = bounded(command, Duration::from_secs(30)).await?;
    anyhow::ensure!(
        output.status.success(),
        "git pull failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

async fn bounded(mut command: Command, deadline: Duration) -> Result<std::process::Output> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let child = command.spawn().context("start git child")?;
    #[cfg(unix)]
    let mut group = ProcessGroup(child.id());
    let output = tokio::time::timeout(deadline, child.wait_with_output())
        .await
        .context("git pull timed out")??;
    #[cfg(unix)]
    {
        group.0 = None;
    }
    Ok(output)
}

#[cfg(unix)]
struct ProcessGroup(Option<u32>);

#[cfg(unix)]
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            // This group was created by OUR child above. Never target the
            // caller's process group or a PID from the request/payload.
            unsafe {
                libc::kill(-(pid as i32), libc::SIGKILL);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn timeout_terminates_transport_descendants() {
        let root = tempfile::tempdir().unwrap();
        let marker = root.path().join("leaked-child");
        fn child(marker: &Path) -> Command {
            let mut command = Command::new("sh");
            command
                .args(["-c", "(sleep 0.2; echo leaked > \"$1\") & wait", "fixture"])
                .arg(marker);
            command
        }
        assert!(bounded(child(&marker), Duration::from_secs(2))
            .await
            .unwrap()
            .status
            .success());
        assert!(marker.exists(), "positive control never ran the descendant");
        std::fs::remove_file(&marker).unwrap();
        assert!(bounded(child(&marker), Duration::from_millis(30))
            .await
            .is_err());
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!marker.exists(), "timed-out transport child survived");
        let cancelled = tokio::spawn(bounded(child(&marker), Duration::from_secs(2)));
        tokio::time::sleep(Duration::from_millis(30)).await;
        cancelled.abort();
        let _ = cancelled.await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!marker.exists(), "cancelled transport child survived");
    }

    #[tokio::test]
    async fn failed_git_is_reported_and_next_command_can_run() {
        let root = tempfile::tempdir().unwrap();
        assert!(pull(root.path()).await.is_err());
        let mut command = Command::new("git");
        command.arg("--version");
        assert!(bounded(command, Duration::from_secs(2))
            .await
            .unwrap()
            .status
            .success());
    }
}
