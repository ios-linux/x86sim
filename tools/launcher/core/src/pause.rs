//! Pausing a running device: every process of its boot runs in one systemd scope (boot::container::scope; the guests
//! and Darling's loaders are moved in by join_scope), and cgroup v2 freezes a cgroup as a whole. A paused phone takes
//! no CPU and keeps its memory, so it resumes where it was, at once, with no boot. The GPU helper (mtlvk) runs outside
//! the scope (one helper may serve several phones) and keeps serving the others.
//!
//! The freeze is the cgroup's own `cgroup.freeze` (not `systemctl freeze`, which needs systemd 254), so the state
//! lives in the kernel: whoever asks sees it, and it ends with the scope. A stop thaws first (instance::stop_container):
//! `darling shutdown` talks to a darlingserver that has to answer. Only a phone at its home screen can be paused: the
//! boot's stall watch (bootwatch) would read a frozen boot as stalled and restart it.
use crate::instance::{Instance, Monitor, Phase};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The scope's cgroup directory of the boot recorded in `st`, while it exists
fn scope_dir(st: &Path) -> Option<PathBuf> {
    let d = crate::oom::cgroup_dir(&crate::oom::unit(st)?);
    d.join("cgroup.freeze").exists().then_some(d)
}

/// The device whose state dir is `st` is paused (its scope frozen, or freezing)
pub fn paused(st: &Path) -> bool {
    scope_dir(st).is_some_and(|d| paused_dir(&d))
}

fn paused_dir(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("cgroup.freeze")).is_ok_and(|v| v.trim() == "1")
}

/// `frozen` of a cgroup.events file: every process of the cgroup is stopped
fn frozen(events: &str) -> Option<bool> {
    events.lines().find_map(|l| l.strip_prefix("frozen ")).map(|v| v.trim() == "1")
}

/// Freezes (`on`) or thaws the scope and waits up to 5 s for the kernel to say it is done
fn set(dir: &Path, on: bool) -> Result<()> {
    std::fs::write(dir.join("cgroup.freeze"), if on { "1" } else { "0" }).with_context(|| format!("writing {}", dir.join("cgroup.freeze").display()))?;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(5) {
        if std::fs::read_to_string(dir.join("cgroup.events")).ok().as_deref().and_then(frozen) == Some(on) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // freezing waits for every task to reach a stop point (one in an uninterruptible disk read takes a moment): the
    // freeze is set and completes by itself
    if on {
        tracing::warn!("{}: not every process stopped within 5 s; the freeze completes when they do", dir.display());
        return Ok(());
    }
    bail!("{}: did not thaw within 5 s", dir.display())
}

/// The running device's scope, or why it cannot be paused / resumed
fn running_scope(inst: &Instance, what: &str) -> Result<PathBuf> {
    let s = Monitor::default().poll(std::slice::from_ref(inst)).into_iter().next().context("no status")?;
    match s.phase {
        Phase::Off => bail!("{}{}", inst.name, crate::ax::OFF_MARK),
        Phase::Stopping => bail!("{} is stopping", inst.name),
        Phase::Starting | Phase::Running if !s.home && !paused(&s.state_dir) => bail!("{} is still starting: {what} it once it reached its home screen", inst.name),
        _ => {}
    }
    scope_dir(&s.state_dir).with_context(|| format!("{} runs without its own systemd scope (no systemd user manager, or X86SIM_IO_MAX=0): it cannot be paused", inst.name))
}

/// Pauses a running device; false when it was paused already
pub fn pause(inst: &Instance) -> Result<bool> {
    let dir = running_scope(inst, "pause")?;
    if paused_dir(&dir) {
        return Ok(false);
    }
    set(&dir, true)?;
    tracing::info!(device = %inst.name, "paused");
    Ok(true)
}

/// Resumes a paused device; false when it was not paused
pub fn resume(inst: &Instance) -> Result<bool> {
    let dir = running_scope(inst, "resume")?;
    if !paused_dir(&dir) {
        return Ok(false);
    }
    set(&dir, false)?;
    tracing::info!(device = %inst.name, "resumed");
    Ok(true)
}

/// Thaws the boot recorded in `st` if it is paused (before a stop); quiet
pub fn thaw(st: &Path) {
    if let Some(dir) = scope_dir(st).filter(|d| paused_dir(d)) {
        if let Err(e) = set(&dir, false) {
            tracing::warn!("thawing before the stop: {e:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_frozen_from_events() {
        assert_eq!(frozen("populated 1\nfrozen 1\n"), Some(true));
        assert_eq!(frozen("populated 1\nfrozen 0\n"), Some(false));
        assert_eq!(frozen("populated 0\n"), None);
    }

    #[test]
    fn a_device_without_a_scope_is_not_paused() {
        let d = std::env::temp_dir().join(format!("x86sim-pause-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(!paused(&d));
        // a recorded scope that no longer exists (the phone stopped some other way)
        crate::oom::record_scope(&d, "x86sim-1");
        assert!(!paused(&d));
        thaw(&d);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
