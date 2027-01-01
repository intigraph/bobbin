//! Process and cgroup memory gauges for `/metrics`.
//!
//! A long-running server that grows to its systemd `MemoryHigh` is reclaim-
//! throttled into a hang rather than OOM-killed and restarted: the scrape keeps
//! answering slowly, then goes dark, and without a memory series there is no
//! growth curve to tell a leak from an undersized limit. These gauges give that
//! curve and the two early-warning signals worth alerting on — cgroup
//! `memory.events high` rising, and memory PSI `full` well above zero — before
//! the service stops answering.
//!
//! Everything here is read from procfs/cgroupfs on each scrape. On a platform
//! or sandbox where a file is absent or unreadable the corresponding series is
//! simply omitted (absence is alertable); nothing here can fail the scrape.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const PROC_SELF_STATUS: &str = "/proc/self/status";
const PROC_SELF_CGROUP: &str = "/proc/self/cgroup";
const CGROUP_ROOT: &str = "/sys/fs/cgroup";

/// `memory.events` keys exported as counters.
const CGROUP_EVENTS: [&str; 4] = ["high", "max", "oom", "oom_kill"];
/// `memory.stat` keys exported as gauges.
const CGROUP_STAT_KEYS: [&str; 2] = ["anon", "file"];

/// Value in bytes of a `/proc/<pid>/status` line such as `VmRSS:  1234 kB`.
pub(crate) fn parse_status_kb(status: &str, key: &str) -> Option<u64> {
    status.lines().find_map(|line| {
        let rest = line.strip_prefix(key)?.strip_prefix(':')?;
        let mut parts = rest.split_whitespace();
        let value: u64 = parts.next()?.parse().ok()?;
        match parts.next() {
            Some("kB") => value.checked_mul(1024),
            None => Some(value),
            Some(_) => None,
        }
    })
}

/// The cgroup v2 path of this process from `/proc/self/cgroup` (`0::/path`).
/// Returns `None` for a v1-only hierarchy, which this module does not read.
pub(crate) fn parse_cgroup_v2_path(cgroup: &str) -> Option<String> {
    cgroup
        .lines()
        .find_map(|line| line.strip_prefix("0::"))
        .map(|p| p.trim().to_string())
}

/// A single-value cgroup file (`memory.current`, `memory.high`, `memory.max`).
/// The literal `max` means unlimited and is returned as `None`.
pub(crate) fn parse_cgroup_value(text: &str) -> Option<u64> {
    let text = text.trim();
    if text == "max" {
        return None;
    }
    text.parse().ok()
}

/// A `key value` line from a flat-keyed cgroup file (`memory.events`, `memory.stat`).
pub(crate) fn parse_flat_keyed(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        (parts.next()? == key)
            .then(|| parts.next()?.parse().ok())
            .flatten()
    })
}

/// `avg10` of the `some`/`full` line of a PSI file, as a 0..=1 ratio.
pub(crate) fn parse_psi_avg10(text: &str, kind: &str) -> Option<f64> {
    let line = text
        .lines()
        .find(|l| l.split_whitespace().next() == Some(kind))?;
    let avg10 = line
        .split_whitespace()
        .find_map(|field| field.strip_prefix("avg10="))?;
    avg10.parse::<f64>().ok().map(|pct| pct / 100.0)
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn own_cgroup_dir() -> Option<PathBuf> {
    let rel = parse_cgroup_v2_path(&read(Path::new(PROC_SELF_CGROUP))?)?;
    let dir = Path::new(CGROUP_ROOT).join(rel.trim_start_matches('/'));
    dir.join("memory.current").exists().then_some(dir)
}

/// Render the memory series for this process.
pub(crate) fn render_memory_metrics() -> String {
    let cgroup_dir = own_cgroup_dir();
    render_from(
        read(Path::new(PROC_SELF_STATUS)).as_deref(),
        cgroup_dir.as_deref(),
    )
}

fn gauge(out: &mut String, name: &str, help: &str, kind: &str) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} {kind}");
}

/// Render from an explicit status text and cgroup directory, so tests can feed
/// fixtures instead of the live process.
pub(crate) fn render_from(status: Option<&str>, cgroup_dir: Option<&Path>) -> String {
    let mut out = String::new();

    if let Some(status) = status {
        if let Some(rss) = parse_status_kb(status, "VmRSS") {
            gauge(
                &mut out,
                "process_resident_memory_bytes",
                "Resident memory size in bytes.",
                "gauge",
            );
            let _ = writeln!(out, "process_resident_memory_bytes {rss}");
        }
        if let Some(anon) = parse_status_kb(status, "RssAnon") {
            gauge(
                &mut out,
                "bobbin_process_anon_resident_memory_bytes",
                "Anonymous (heap) resident memory in bytes; growth here with a fixed index is a leak signal.",
                "gauge",
            );
            let _ = writeln!(out, "bobbin_process_anon_resident_memory_bytes {anon}");
        }
    }

    let Some(dir) = cgroup_dir else {
        return out;
    };

    for (file, name, help) in [
        (
            "memory.current",
            "bobbin_cgroup_memory_current_bytes",
            "Memory charged to this service's cgroup.",
        ),
        (
            "memory.high",
            "bobbin_cgroup_memory_high_bytes",
            "cgroup memory.high throttle threshold (absent when unlimited).",
        ),
        (
            "memory.max",
            "bobbin_cgroup_memory_max_bytes",
            "cgroup memory.max hard limit (absent when unlimited).",
        ),
    ] {
        if let Some(v) = read(&dir.join(file))
            .as_deref()
            .and_then(parse_cgroup_value)
        {
            gauge(&mut out, name, help, "gauge");
            let _ = writeln!(out, "{name} {v}");
        }
    }

    if let Some(events) = read(&dir.join("memory.events")) {
        let name = "bobbin_cgroup_memory_events_total";
        gauge(
            &mut out,
            name,
            "cgroup memory.events counters; a rising high count means the service is being reclaim-throttled.",
            "counter",
        );
        for event in CGROUP_EVENTS {
            if let Some(v) = parse_flat_keyed(&events, event) {
                let _ = writeln!(out, "{name}{{event=\"{event}\"}} {v}");
            }
        }
    }

    if let Some(stat) = read(&dir.join("memory.stat")) {
        let name = "bobbin_cgroup_memory_stat_bytes";
        gauge(
            &mut out,
            name,
            "Selected cgroup memory.stat fields; file near zero means the index page cache was squeezed out.",
            "gauge",
        );
        for key in CGROUP_STAT_KEYS {
            if let Some(v) = parse_flat_keyed(&stat, key) {
                let _ = writeln!(out, "{name}{{type=\"{key}\"}} {v}");
            }
        }
    }

    if let Some(psi) = read(&dir.join("memory.pressure")) {
        let name = "bobbin_cgroup_memory_pressure_avg10_ratio";
        gauge(
            &mut out,
            name,
            "Memory PSI avg10 for this cgroup as a 0..1 ratio; sustained full above ~0.2 precedes a throttling hang.",
            "gauge",
        );
        for kind in ["some", "full"] {
            if let Some(v) = parse_psi_avg10(&psi, kind) {
                let _ = writeln!(out, "{name}{{kind=\"{kind}\"}} {v}");
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = "Name:\tbobbin\nVmHWM:\t 3532516 kB\nVmRSS:\t 3495528 kB\nRssAnon:\t 3436204 kB\nRssFile:\t   59324 kB\nThreads:\t27\n";

    #[test]
    fn parses_status_kb_lines_to_bytes() {
        assert_eq!(parse_status_kb(STATUS, "VmRSS"), Some(3_495_528 * 1024));
        assert_eq!(parse_status_kb(STATUS, "RssAnon"), Some(3_436_204 * 1024));
        // Prefix of another key must not match (VmRSS vs VmRSSX style).
        assert_eq!(parse_status_kb(STATUS, "Vm"), None);
        assert_eq!(parse_status_kb(STATUS, "Threads"), Some(27));
        assert_eq!(parse_status_kb(STATUS, "VmSwap"), None);
    }

    #[test]
    fn parses_cgroup_v2_path_and_ignores_v1() {
        assert_eq!(
            parse_cgroup_v2_path("0::/system.slice/bobbin.service\n").as_deref(),
            Some("/system.slice/bobbin.service")
        );
        assert_eq!(parse_cgroup_v2_path("4:memory:/foo\n"), None);
    }

    #[test]
    fn cgroup_max_means_unlimited() {
        assert_eq!(parse_cgroup_value("3221225472\n"), Some(3_221_225_472));
        assert_eq!(parse_cgroup_value("max\n"), None);
    }

    #[test]
    fn parses_psi_and_flat_keyed() {
        let psi = "some avg10=83.04 avg60=82.75 avg300=71.73 total=579341386\nfull avg10=83.00 avg60=82.61 avg300=71.62 total=577325653\n";
        assert!((parse_psi_avg10(psi, "full").unwrap() - 0.83).abs() < 1e-9);
        assert!((parse_psi_avg10(psi, "some").unwrap() - 0.8304).abs() < 1e-9);
        let events = "low 0\nhigh 669772\nmax 0\noom 0\noom_kill 0\n";
        assert_eq!(parse_flat_keyed(events, "high"), Some(669_772));
        assert_eq!(parse_flat_keyed(events, "oom_group_kill"), None);
    }

    #[test]
    fn renders_fixture_cgroup_and_omits_unlimited() {
        let dir = tempfile::tempdir().unwrap();
        let w = |f: &str, s: &str| std::fs::write(dir.path().join(f), s).unwrap();
        w("memory.current", "3530653696\n");
        w("memory.high", "3221225472\n");
        w("memory.max", "max\n");
        w(
            "memory.events",
            "low 0\nhigh 669772\nmax 0\noom 0\noom_kill 0\n",
        );
        w(
            "memory.stat",
            "anon 3518672896\nfile 978944\nkernel 9793536\n",
        );
        w(
            "memory.pressure",
            "some avg10=83.04 avg60=1 avg300=1 total=1\nfull avg10=83.00 avg60=1 avg300=1 total=1\n",
        );
        let out = render_from(Some(STATUS), Some(dir.path()));
        assert!(out.contains("process_resident_memory_bytes 3579420672\n"));
        assert!(out.contains("bobbin_process_anon_resident_memory_bytes 3518672896\n"));
        assert!(out.contains("bobbin_cgroup_memory_current_bytes 3530653696\n"));
        assert!(out.contains("bobbin_cgroup_memory_high_bytes 3221225472\n"));
        assert!(!out.contains("bobbin_cgroup_memory_max_bytes"));
        assert!(out.contains("bobbin_cgroup_memory_events_total{event=\"high\"} 669772\n"));
        assert!(out.contains("bobbin_cgroup_memory_stat_bytes{type=\"file\"} 978944\n"));
        assert!(out.contains("bobbin_cgroup_memory_pressure_avg10_ratio{kind=\"full\"} 0.83\n"));
        assert!(out.contains("# TYPE bobbin_cgroup_memory_events_total counter\n"));
    }

    #[test]
    fn missing_sources_render_nothing_and_never_panic() {
        assert_eq!(render_from(None, None), "");
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(render_from(None, Some(empty.path())), "");
        // Live read must not panic whatever the host provides.
        let _ = render_memory_metrics();
    }
}
