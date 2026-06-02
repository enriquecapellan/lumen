//! Owns the projection child process and the stdin pipe we send commands over.
//!
//! The projection binary is expected to sit next to this one (same `target`
//! dir), which is the case for both `cargo run` and a packaged build.

use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command as ProcCommand, Stdio};

use anyhow::{Context, Result};
use lumen_core::Command;

pub struct ProjectionLink {
    child: Child,
    stdin: ChildStdin,
}

impl ProjectionLink {
    /// Find and launch the sibling `lumen-projection` binary with piped stdin.
    pub fn spawn() -> Result<ProjectionLink> {
        let exe = std::env::current_exe().context("locating current executable")?;
        let dir = exe.parent().context("executable has no parent dir")?;
        let name = if cfg!(windows) {
            "lumen-projection.exe"
        } else {
            "lumen-projection"
        };
        let bin: PathBuf = dir.join(name);

        let mut child = ProcCommand::new(&bin)
            .stdin(Stdio::piped())
            .spawn()
            .with_context(|| {
                format!(
                    "spawning projection binary at {} (did you `cargo build`?)",
                    bin.display()
                )
            })?;
        let stdin = child.stdin.take().context("projection stdin unavailable")?;
        Ok(ProjectionLink { child, stdin })
    }

    /// Send one command. Errors are logged, not fatal — the operator keeps running.
    pub fn send(&mut self, cmd: &Command) {
        if let Err(e) = cmd.write_line(&mut self.stdin) {
            eprintln!("lumen-operator: failed to send {cmd:?}: {e}");
        }
    }
}

impl Drop for ProjectionLink {
    fn drop(&mut self) {
        // Best-effort graceful close, then make sure the child is gone.
        self.send(&Command::Quit);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
