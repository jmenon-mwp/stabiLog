//! Problems, sleeps, shutdowns and kernel versions from the systemd journal,
//! read as `journalctl -o json` lines (one JSON object per entry).
//!
//! The journal is far too big to read whole, so the app asks journalctl only
//! for the entries in `MATCHES`, and `classify` sorts out what they mean.
//! Message IDs are systemd's, from its message catalog
//! (`/usr/lib/systemd/catalog/systemd.catalog`).

use std::collections::HashMap;

use serde_json::Value;

use crate::event::{Event, Kind, Ts};

/// "Process X dumped core" (systemd-coredump).
const COREDUMP: &str = "fc2e22bc6ee647b6b90729ab34a250b1";
/// "Unit failed".
const UNIT_FAILED: &str = "d9b373ed55a64feb8242e02dbe79a49c";
/// "systemd-oomd killed one or more processes in unit".
const OOMD_KILL: &str = "d989611b15e44c9dbf31e3c81256e4ed";
/// "System sleep state entered".
const SLEEP_ENTERED: &str = "6bbd95ee977941e497c48be27c254128";
/// "System shutdown initiated" (logind).
const SHUTDOWN: &str = "98268866d1d54a499c4e98921d93bc40";
/// "A start job for unit has finished successfully", with
/// UNIT=shutdown.target: the system reached its shutdown.
const JOB_DONE: &str = "39f53479d3a045ac8e11786248231fbf";

/// journalctl match arguments for everything `classify` understands; `+`
/// separates alternatives. Kernel messages are limited to notice and worse
/// (the "Linux version" line is a notice).
pub const MATCHES: &[&str] = &[
    "MESSAGE_ID=fc2e22bc6ee647b6b90729ab34a250b1",
    "+",
    "MESSAGE_ID=d9b373ed55a64feb8242e02dbe79a49c",
    "+",
    "MESSAGE_ID=d989611b15e44c9dbf31e3c81256e4ed",
    "+",
    "MESSAGE_ID=6bbd95ee977941e497c48be27c254128",
    "+",
    "MESSAGE_ID=98268866d1d54a499c4e98921d93bc40",
    "+",
    "MESSAGE_ID=39f53479d3a045ac8e11786248231fbf",
    "UNIT=shutdown.target",
    "+",
    "_TRANSPORT=kernel",
    "PRIORITY=0",
    "PRIORITY=1",
    "PRIORITY=2",
    "PRIORITY=3",
    "PRIORITY=4",
    "PRIORITY=5",
    "+",
    "SYSLOG_IDENTIFIER=systemd-sleep",
];

/// One journal entry's fields.
#[derive(Debug, Default)]
pub struct Entry {
    fields: HashMap<String, String>,
}

impl Entry {
    /// Reads one line of `journalctl -o json`. Fields journald stored as
    /// bytes (not valid UTF-8) come as arrays of numbers; a field logged
    /// more than once comes as an array of values: the first is kept.
    pub fn parse(line: &str) -> Option<Entry> {
        let Value::Object(map) = serde_json::from_str(line).ok()? else {
            return None;
        };
        let mut fields = HashMap::new();
        for (name, value) in map {
            let text = match value {
                Value::String(s) => s,
                Value::Array(items) if items.iter().all(Value::is_u64) => {
                    let bytes: Vec<u8> = items
                        .iter()
                        .filter_map(|v| v.as_u64())
                        .map(|b| b as u8)
                        .collect();
                    String::from_utf8_lossy(&bytes).into_owned()
                }
                Value::Array(items) => match items.into_iter().next() {
                    Some(Value::String(s)) => s,
                    _ => continue,
                },
                _ => continue,
            };
            fields.insert(name, text);
        }
        Some(Entry { fields })
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.fields.get(name).map(String::as_str)
    }

    fn message(&self) -> &str {
        self.get("MESSAGE").unwrap_or("")
    }

    /// Seconds, from the entry's wall-clock time in microseconds.
    pub fn at(&self) -> Option<Ts> {
        let micros: i64 = self.get("__REALTIME_TIMESTAMP")?.parse().ok()?;
        Some(micros.div_euclid(1_000_000))
    }

    pub fn boot(&self) -> Option<&str> {
        self.get("_BOOT_ID")
    }

    pub fn cursor(&self) -> Option<&str> {
        self.get("__CURSOR")
    }

    #[cfg(test)]
    pub fn from_pairs(pairs: &[(&str, &str)]) -> Entry {
        Entry {
            fields: pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }
}

/// What an entry tells us.
#[derive(Debug, PartialEq)]
pub enum Found {
    Event(Event),
    /// The kernel a boot runs.
    KernelVersion {
        boot: String,
        version: String,
    },
    /// The boot ended in an orderly way.
    CleanShutdown {
        boot: String,
    },
}

/// What an entry means, if anything.
pub fn classify(entry: &Entry) -> Option<Found> {
    let at = entry.at()?;
    let boot = entry.boot().map(str::to_string);
    let message = entry.message();
    let event = |kind: Kind, subject: &str| {
        let mut e = Event::new(key(entry, at), at, kind, subject);
        e.boot = boot.clone();
        e.detail = message.trim().to_string();
        e
    };

    match entry.get("MESSAGE_ID") {
        Some(COREDUMP) => {
            let subject = entry
                .get("COREDUMP_EXE")
                .or(entry.get("COREDUMP_COMM"))
                .unwrap_or("unknown program");
            let mut e = event(Kind::AppCrash, subject);
            if let Some(signal) = entry.get("COREDUMP_SIGNAL_NAME") {
                e.detail = format!("{signal}: {}", first_line(message));
            } else {
                e.detail = first_line(message).to_string();
            }
            return Some(Found::Event(e));
        }
        Some(UNIT_FAILED) => {
            let unit = entry.get("UNIT").or(entry.get("USER_UNIT"))?;
            // Transient units (run-*, a command someone ran) aren't services.
            if unit.starts_with("run-") {
                return None;
            }
            return Some(Found::Event(event(Kind::ServiceFailed, unit)));
        }
        Some(OOMD_KILL) => {
            let unit = entry
                .get("UNIT")
                .or(entry.get("USER_UNIT"))
                .unwrap_or("a program");
            return Some(Found::Event(event(Kind::OutOfMemory, unit)));
        }
        Some(SLEEP_ENTERED) => {
            let state = entry.get("SLEEP").unwrap_or("suspend");
            return Some(Found::Event(event(Kind::Slept, state)));
        }
        Some(SHUTDOWN) => return boot.map(|boot| Found::CleanShutdown { boot }),
        Some(JOB_DONE) if entry.get("UNIT") == Some("shutdown.target") => {
            return boot.map(|boot| Found::CleanShutdown { boot });
        }
        _ => {}
    }

    if entry.get("SYSLOG_IDENTIFIER") == Some("systemd-sleep") {
        let failed = message.contains("Failed to put system to sleep")
            || message.contains("Failed to suspend")
            || message.contains("Failed to hibernate");
        return failed.then(|| Found::Event(event(Kind::SuspendFailed, "suspend")));
    }

    if entry.get("_TRANSPORT") == Some("kernel") {
        return kernel(message, boot.as_deref()).map(|(kind, subject)| match kind {
            KernelLine::Version => Found::KernelVersion {
                boot: boot.clone().unwrap_or_default(),
                version: subject,
            },
            KernelLine::Problem(kind) => Found::Event(event(kind, &subject)),
        });
    }
    None
}

enum KernelLine {
    Version,
    Problem(Kind),
}

/// A kernel message: the version line, or a problem and its subject.
fn kernel(message: &str, boot: Option<&str>) -> Option<(KernelLine, String)> {
    let m = message.trim();
    if let Some(rest) = m.strip_prefix("Linux version ") {
        if boot.is_some() {
            let version = rest.split_whitespace().next()?;
            return Some((KernelLine::Version, version.to_string()));
        }
        return None;
    }
    if m.starts_with("Out of memory: Killed process")
        || m.starts_with("Memory cgroup out of memory: Killed process")
    {
        let name = between(m, '(', ')').unwrap_or("a program");
        return Some((KernelLine::Problem(Kind::OutOfMemory), name.to_string()));
    }
    if let Some(driver) = gpu_fault(m) {
        return Some((KernelLine::Problem(Kind::GpuFault), driver.to_string()));
    }
    if m.contains("Some devices failed to suspend")
        || m.contains("Freezing of tasks failed")
        || m.contains("Freezing user space processes failed")
        || (m.starts_with("PM: ") && m.contains("failed to suspend"))
    {
        return Some((KernelLine::Problem(Kind::SuspendFailed), "suspend".into()));
    }
    if let Some(rest) = m.strip_prefix("WARNING: CPU:") {
        let at = rest.split_once(" at ").map_or("", |(_, place)| place);
        return Some((KernelLine::Problem(Kind::KernelWarning), warning_place(at)));
    }
    if m.starts_with("BUG: ")
        || m.starts_with("Oops: ")
        || m.starts_with("kernel BUG at ")
        || m.starts_with("general protection fault")
        || m.starts_with("Kernel panic")
        || m.starts_with("watchdog: BUG: soft lockup")
        || m.contains("blocked for more than")
    {
        return Some((KernelLine::Problem(Kind::KernelOops), normalize(m)));
    }
    None
}

/// The graphics driver of a GPU hang, reset or fault message.
fn gpu_fault(m: &str) -> Option<&'static str> {
    let lower = m.to_ascii_lowercase();
    let fault = lower.contains("gpu reset")
        || lower.contains("gpu hang")
        || lower.contains("gpu fault")
        || lower.contains("ring gfx timeout")
        || lower.contains("job timeout")
        || lower.contains("gpu has fallen off the bus")
        || lower.starts_with("nvrm: xid")
        || lower.contains("page fault") && lower.contains("amdgpu");
    if !fault {
        return None;
    }
    [
        "amdgpu", "i915", "xe", "nouveau", "radeon", "nvrm", "nvidia",
    ]
    .into_iter()
    .find(|d| {
        lower.starts_with(d)
            || lower.contains(&format!(" {d} "))
            || lower.contains(&format!("[{d}]"))
            || lower.contains(&format!("{d}:"))
    })
    .map(|d| match d {
        "nvrm" | "nvidia" => "nvidia",
        "xe" => "xe",
        d => d,
    })
    .or(Some("graphics"))
}

/// Where a kernel WARNING fired, without line numbers or offsets (they
/// change between kernel versions): "drivers/gpu/drm/foo.c:123 bar+0x1c/0x40
/// [amdgpu]" becomes "drivers/gpu/drm/foo.c bar [amdgpu]".
fn warning_place(at: &str) -> String {
    let words: Vec<&str> = at.split_whitespace().collect();
    let mut out = Vec::new();
    if let Some(file) = words.first() {
        out.push(file.split(':').next().unwrap_or(file).to_string());
    }
    if let Some(func) = words.get(1).filter(|w| !w.starts_with('[')) {
        out.push(func.split('+').next().unwrap_or(func).to_string());
    }
    if let Some(module) = words.iter().find(|w| w.starts_with('[')) {
        out.push(module.to_string());
    }
    if out.is_empty() {
        "unknown place".into()
    } else {
        out.join(" ")
    }
}

/// A message with its numbers, addresses and process details taken out, so
/// the same problem gets the same subject each time.
pub fn normalize(m: &str) -> String {
    let m = m.split(", address").next().unwrap_or(m);
    let words: Vec<String> = m
        .split_whitespace()
        .map(|w| {
            let bare = w.trim_matches(|c: char| ",.:;()[]".contains(c));
            let numeric = !bare.is_empty()
                && (bare.starts_with("0x")
                    || bare.chars().all(|c| c.is_ascii_digit())
                    || (bare.len() >= 8 && bare.chars().all(|c| c.is_ascii_hexdigit())));
            if numeric {
                "#".to_string()
            } else {
                w.to_string()
            }
        })
        .collect();
    let joined = words.join(" ");
    // "task foo:123 blocked for more than 120 seconds" -> "task foo blocked ..."
    joined
        .split_whitespace()
        .map(|w| match w.rsplit_once(':') {
            Some((name, num)) if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) => name,
            _ => w,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn between(s: &str, open: char, close: char) -> Option<&str> {
    let start = s.find(open)? + open.len_utf8();
    let end = start + s[start..].find(close)?;
    Some(&s[start..end])
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or("").trim()
}

/// A key that stays the same for the same entry: its cursor, else its boot,
/// time and message.
fn key(entry: &Entry, at: Ts) -> String {
    match entry.cursor() {
        Some(c) => format!("journal {c}"),
        None => format!(
            "journal {} {} {} {}",
            entry.boot().unwrap_or("-"),
            at,
            entry.get("MESSAGE_ID").unwrap_or("-"),
            entry.message()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "1796085724000000";

    fn found(pairs: &[(&str, &str)]) -> Option<Found> {
        let mut all = vec![("__REALTIME_TIMESTAMP", T), ("_BOOT_ID", "b1")];
        all.extend_from_slice(pairs);
        classify(&Entry::from_pairs(&all))
    }

    fn event(pairs: &[(&str, &str)]) -> Event {
        match found(pairs) {
            Some(Found::Event(e)) => e,
            other => panic!("not an event: {other:?}"),
        }
    }

    #[test]
    fn reads_json_lines_including_byte_arrays() {
        let line = r#"{"__REALTIME_TIMESTAMP":"1796085724123456","MESSAGE":[104,105],"_BOOT_ID":"b1","REPEATED":["a","b"]}"#;
        let e = Entry::parse(line).unwrap();
        assert_eq!(e.get("MESSAGE"), Some("hi"));
        assert_eq!(e.get("REPEATED"), Some("a"));
        assert_eq!(e.at(), Some(1_796_085_724));
        assert!(Entry::parse("not json").is_none());
    }

    #[test]
    fn crashes_name_the_program_and_signal() {
        let e = event(&[
            ("MESSAGE_ID", COREDUMP),
            ("COREDUMP_EXE", "/usr/lib/firefox/firefox"),
            ("COREDUMP_SIGNAL_NAME", "SIGSEGV"),
            (
                "MESSAGE",
                "Process 4242 (firefox) of user 1000 dumped core.\n\nStack trace...",
            ),
        ]);
        assert_eq!(
            (e.kind, e.subject.as_str()),
            (Kind::AppCrash, "/usr/lib/firefox/firefox")
        );
        assert_eq!(
            e.detail,
            "SIGSEGV: Process 4242 (firefox) of user 1000 dumped core."
        );
        assert_eq!(e.boot.as_deref(), Some("b1"));
    }

    #[test]
    fn failed_units_but_not_transient_ones() {
        let e = event(&[("MESSAGE_ID", UNIT_FAILED), ("UNIT", "cups.service")]);
        assert_eq!(
            (e.kind, e.subject.as_str()),
            (Kind::ServiceFailed, "cups.service")
        );
        let e = event(&[
            ("MESSAGE_ID", UNIT_FAILED),
            ("USER_UNIT", "pipewire.service"),
        ]);
        assert_eq!(e.subject, "pipewire.service");
        assert_eq!(
            found(&[("MESSAGE_ID", UNIT_FAILED), ("UNIT", "run-r1234.scope")]),
            None
        );
    }

    #[test]
    fn kernel_problems() {
        let k = |m: &str| found(&[("_TRANSPORT", "kernel"), ("MESSAGE", m)]);
        let ev = |m: &str| match k(m) {
            Some(Found::Event(e)) => (e.kind, e.subject),
            other => panic!("{m}: {other:?}"),
        };
        assert_eq!(
            k("Linux version 7.0.0-56-generic (buildd@lcy02) (gcc 15.2.0) #56-Ubuntu SMP"),
            Some(Found::KernelVersion {
                boot: "b1".into(),
                version: "7.0.0-56-generic".into()
            })
        );
        assert_eq!(
            ev("Out of memory: Killed process 4242 (chrome) total-vm:123kB, anon-rss:1kB"),
            (Kind::OutOfMemory, "chrome".into())
        );
        assert_eq!(
            ev("amdgpu 0000:03:00.0: amdgpu: GPU reset begin!"),
            (Kind::GpuFault, "amdgpu".into())
        );
        assert_eq!(
            ev("i915 0000:00:02.0: [drm] GPU HANG: ecode 12:1:85dffffb, in gnome-shell [1234]"),
            (Kind::GpuFault, "i915".into())
        );
        assert_eq!(
            ev("NVRM: Xid (PCI:0000:01:00): 79, pid=1234, GPU has fallen off the bus."),
            (Kind::GpuFault, "nvidia".into())
        );
        assert_eq!(
            ev("PM: Some devices failed to suspend, or early wake event detected"),
            (Kind::SuspendFailed, "suspend".into())
        );
        assert_eq!(
            ev(
                "WARNING: CPU: 3 PID: 812 at drivers/gpu/drm/amd/display/dc/core/dc.c:1234 dc_commit_state+0x1c/0x40 [amdgpu]"
            ),
            (
                Kind::KernelWarning,
                "drivers/gpu/drm/amd/display/dc/core/dc.c dc_commit_state [amdgpu]".into()
            )
        );
        assert_eq!(
            ev("BUG: kernel NULL pointer dereference, address: 0000000000000008"),
            (
                Kind::KernelOops,
                "BUG: kernel NULL pointer dereference".into()
            )
        );
        assert_eq!(
            ev("INFO: task kworker/u16:3:123 blocked for more than 122 seconds."),
            (
                Kind::KernelOops,
                "INFO: task kworker/u16:3 blocked for more than # seconds.".into()
            )
        );
        assert_eq!(k("usb 1-1: new high-speed USB device number 2"), None);
    }

    #[test]
    fn sleep_shutdown_and_sleep_failures() {
        let e = event(&[("MESSAGE_ID", SLEEP_ENTERED), ("SLEEP", "suspend")]);
        assert_eq!(e.kind, Kind::Slept);
        assert_eq!(
            found(&[("MESSAGE_ID", SHUTDOWN)]),
            Some(Found::CleanShutdown { boot: "b1".into() })
        );
        assert_eq!(
            found(&[("MESSAGE_ID", JOB_DONE), ("UNIT", "shutdown.target")]),
            Some(Found::CleanShutdown { boot: "b1".into() })
        );
        assert_eq!(
            found(&[("MESSAGE_ID", JOB_DONE), ("UNIT", "cups.service")]),
            None
        );
        let e = event(&[
            ("SYSLOG_IDENTIFIER", "systemd-sleep"),
            (
                "MESSAGE",
                "Failed to put system to sleep. System resumed again: Device or resource busy",
            ),
        ]);
        assert_eq!(e.kind, Kind::SuspendFailed);
        assert_eq!(
            found(&[
                ("SYSLOG_IDENTIFIER", "systemd-sleep"),
                ("MESSAGE", "Entering sleep state 'suspend'...")
            ]),
            None
        );
    }

    #[test]
    fn keys_use_the_cursor() {
        let e = event(&[
            ("MESSAGE_ID", UNIT_FAILED),
            ("UNIT", "a.service"),
            ("__CURSOR", "s=abc;i=1"),
        ]);
        assert_eq!(e.key, "journal s=abc;i=1");
    }
}
