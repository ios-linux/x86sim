//! A device the kernel's OOM killer hit: said by phones_list / sim_status (`oom`) and by every tool that finds the
//! device off, instead of a bare `off` (unity3 dogfood: a host-wide OOM killed a phone's darlingserver during an
//! install next to a launching Unity game, and the agent found out from journalctl).
//!
//! A boot records its systemd scope's unit in the device's state dir (`scope`); a stop that x86Sim makes removes it.
//! So a device that is off and still has the file died some other way: the user journal says whether the OOM killer
//! killed something in that unit, the kernel's lines which process and whether the host or the scope's own cap
//! (MemoryMax, X86SIM_MEM_MAX) ran out. A running device's scope counts OOM kills in its `memory.events` (a guest
//! process the killer took; launchd may have restarted it). The answer is kept in `oom.txt` beside it, so the journal
//! is read once per kill.

use std::path::Path;
use std::time::Duration;

const SCOPE: &str = "scope";
const CACHE: &str = "oom.txt";

/// The boot's scope (unit name without ".scope"), a fresh boot: no OOM so far
pub fn record_scope(st: &Path, unit: &str) {
    let _ = std::fs::remove_file(st.join(CACHE));
    let _ = std::fs::write(st.join(SCOPE), format!("{unit}.scope\n"));
}

/// A stop x86Sim made: an off device is not lost
pub fn stopped(st: &Path) {
    let _ = std::fs::remove_file(st.join(SCOPE));
    let _ = std::fs::remove_file(st.join(CACHE));
}

/// The boot's scope unit ("x86sim-N.scope") as recorded in the state dir, if a boot recorded one
pub(crate) fn unit(st: &Path) -> Option<String> {
    std::fs::read_to_string(st.join(SCOPE)).ok().map(|s| s.trim().to_string()).filter(|s| s.ends_with(".scope") && !s.contains('/'))
}

/// A scope's cgroup directory (under the user manager's x86sim.slice)
pub(crate) fn cgroup_dir(unit: &str) -> std::path::PathBuf {
    // SAFETY: plain libc call.
    let uid = unsafe { libc::getuid() };
    format!("/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/x86sim.slice/{unit}").into()
}

/// The scope's OOM kills so far (`memory.events` oom_kill), while it exists
fn kills(unit: &str) -> Option<u64> {
    std::fs::read_to_string(cgroup_dir(unit).join("memory.events")).ok()?.lines().find_map(|l| l.strip_prefix("oom_kill ")?.trim().parse().ok())
}

/// What the OOM killer did to this device's boot, if anything: `running` says whether the device still runs
pub fn note(st: &Path, running: bool) -> Option<String> {
    let unit = unit(st)?;
    // a running device: only when its scope counted a kill (cheap, read every poll); an off one: once
    let key = if running { format!("kills {}", kills(&unit).filter(|&n| n > 0)?) } else { "off".to_string() };
    let cache = st.join(CACHE);
    if let Some((k, v)) = std::fs::read_to_string(&cache).ok().as_deref().and_then(|c| c.split_once('\n')) {
        if k == key {
            return Some(v.trim().to_string()).filter(|v| !v.is_empty());
        }
    }
    let found = lookup(&unit, running);
    let _ = std::fs::write(&cache, format!("{key}\n{}\n", found.as_deref().unwrap_or("")));
    found
}

fn journal(args: &[&str]) -> String {
    let mut c = std::process::Command::new("journalctl");
    c.args(["-q", "--no-pager"]).args(args).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    crate::devlife::run_within(&mut c, Duration::from_secs(5)).ok().flatten().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

fn lookup(unit: &str, running: bool) -> Option<String> {
    // "<unix time> host systemd[N]: x86sim-N.scope: The kernel OOM killer killed some processes in this unit."
    let user = journal(&["--user", "-u", unit, "-o", "short-unix", "-g", "OOM killer"]);
    let t: f64 = user.lines().last()?.split_whitespace().next()?.parse().ok()?;
    let kernel = journal(&["-k", "-o", "cat", "--since", &format!("@{}", t as u64 - 5), "--until", &format!("@{}", t as u64 + 5)]);
    Some(describe(t, &kernel, unit, running))
}

/// The note from the time of the kill and the kernel's lines around it
fn describe(t: f64, kernel: &str, unit: &str, running: bool) -> String {
    let when = crate::capture::local_time(t);
    // "oom-kill:constraint=CONSTRAINT_NONE,...,task_memcg=/.../x86sim-N.scope,task=darlingserver,pid=7,uid=1000"
    let ours = kernel.lines().filter(|l| l.starts_with("oom-kill:") && l.contains(&format!("/{unit},"))).last();
    let field = |l: &str, k: &str| l.split(',').find_map(|f| f.split_once('=').filter(|(n, _)| n.ends_with(k)).map(|(_, v)| v.to_string()));
    let what = ours.and_then(|l| {
        let task = field(l, "task")?;
        let pid = field(l, "pid").unwrap_or_default();
        // "Out of memory: Killed process 7 (darlingserver) total-vm:...kB, anon-rss:1740716kB, ..."
        let rss = kernel
            .lines()
            .find(|k| k.contains(&format!("Killed process {pid} (")))
            .and_then(|k| k.split("anon-rss:").nth(1)?.split("kB").next()?.parse::<f64>().ok())
            .map(|kb| format!(", {:.1} GB", kb / 1048576.0))
            .unwrap_or_default();
        let why = match field(l, "constraint").as_deref() {
            Some("CONSTRAINT_MEMCG") => "its scope reached its memory cap (MemoryMax: X86SIM_MEM_MAX, sim_limits)",
            _ => "the host ran out of memory",
        };
        Some(format!("{why}: the kernel's OOM killer killed its {task} (pid {pid}{rss})"))
    });
    let what = what.unwrap_or_else(|| "the kernel's OOM killer killed processes in it".to_string());
    if running {
        format!("OOM kill at {when}: {what}")
    } else {
        format!("lost at {when}: {what}. Start it again (sim_start); fewer devices or apps at once, or more free memory (sim_limits), keep it from happening")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KERNEL: &str = "Hyprland invoked oom-killer: gfp_mask=0x40dc0\n\
oom-kill:constraint=CONSTRAINT_NONE,nodemask=(null),cpuset=user.slice,mems_allowed=0,global_oom,task_memcg=/user.slice/user-1000.slice/user@1000.service/x86sim.slice/x86sim-1644904.scope,task=darlingserver,pid=1644955,uid=1000\n\
Out of memory: Killed process 1644955 (darlingserver) total-vm:10979740kB, anon-rss:1740716kB, file-rss:6724kB, shmem-rss:6360kB, UID:1000 pgtables:21556kB oom_score_adj:1000\n";

    /// the unity3 round's kill (2026-12-09 15:39, the journal's lines as they were)
    #[test]
    fn a_host_oom_names_the_process() {
        let n = describe(1765319969.0, KERNEL, "x86sim-1644904.scope", false);
        assert!(n.starts_with("lost at "), "{n}");
        assert!(n.contains("the host ran out of memory: the kernel's OOM killer killed its darlingserver (pid 1644955, 1.7 GB)"), "{n}");
        assert!(n.contains("sim_start"), "{n}");
        // another scope's kill is not this one's
        let n = describe(1765319969.0, KERNEL, "x86sim-1.scope", true);
        assert!(n.starts_with("OOM kill at ") && n.ends_with("the kernel's OOM killer killed processes in it"), "{n}");
    }

    #[test]
    fn a_scope_cap_says_so() {
        let k = KERNEL.replace("CONSTRAINT_NONE", "CONSTRAINT_MEMCG");
        assert!(describe(0.0, &k, "x86sim-1644904.scope", true).contains("its scope reached its memory cap"));
    }

    #[test]
    fn a_stopped_device_has_no_note() {
        let d = std::env::temp_dir().join(format!("oom-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        record_scope(&d, "x86sim-1");
        assert_eq!(unit(&d).as_deref(), Some("x86sim-1.scope"));
        stopped(&d);
        assert_eq!(note(&d, false), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
