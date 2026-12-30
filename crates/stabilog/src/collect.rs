//! Reading the system's logs into the store. Everything here runs as the
//! user: it reads the journal through `journalctl` (all of it for members of
//! the adm or systemd-journal group, otherwise only the user's own),
//! dpkg's logs and readable crash reports, and asks dpkg which package a
//! crashed program comes from. It writes nothing but its own database.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use chrono::{Local, NaiveDateTime, TimeZone};
use stabilog_core::analysis::boot_events;
use stabilog_core::journal::{self, Entry, Found};
use stabilog_core::{Event, Kind, Ts, apport, apt, dpkg};

use crate::store::Store;

/// What a scan found.
#[derive(Default)]
pub struct Scan {
    /// Events stored for the first time.
    pub new: Vec<Event>,
    /// Something limits what could be read (shown in the window).
    pub note: Option<String>,
}

/// Local wall-clock time (as dpkg and apport write it) to UTC.
pub fn local_to_utc(t: NaiveDateTime) -> Option<Ts> {
    Local
        .from_local_datetime(&t)
        .earliest()
        .map(|t| t.timestamp())
}

/// The running boot's ID, as the journal writes it (no dashes).
pub fn current_boot() -> Option<String> {
    let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    Some(id.trim().replace('-', ""))
}

/// Reads whatever is new in the logs into the store.
pub fn scan(store: &mut Store) -> Result<Scan, String> {
    let mut scan = Scan::default();
    let mut found = Vec::new();

    read_boots(store)?;
    scan.note = read_journal(store, &mut found)?;
    read_logs(
        store,
        &mut found,
        "/var/log",
        "dpkg.log",
        "dpkg_read",
        dpkg::parse,
    );
    read_logs(
        store,
        &mut found,
        "/var/log/apt",
        "history.log",
        "apt_read",
        apt::parse,
    );
    read_apport(&mut found);

    let mut new = store.add_events(&found)?;
    // Events the boots imply (kernel changes, unexpected shutdowns) are
    // stored too, so they're noticed once, like any other.
    let boots = store.boots(current_boot().as_deref())?;
    new.extend(store.add_events(&boot_events(&boots))?);
    find_packages(store, &mut new);
    store.set("last_scan", &chrono::Utc::now().timestamp().to_string())?;
    match &scan.note {
        Some(note) => store.set("note", note)?,
        None => store.set("note", "")?,
    }
    new.sort_by_key(|e| e.at);
    scan.new = new;
    Ok(scan)
}

/// `journalctl --list-boots` as JSON: each boot's ID and time span.
fn read_boots(store: &mut Store) -> Result<(), String> {
    let Ok(out) = Command::new("journalctl")
        .args(["--list-boots", "-o", "json", "--no-pager"])
        .stderr(Stdio::null())
        .output()
    else {
        return Ok(()); // no journalctl: nothing to read
    };
    let Ok(serde_json::Value::Array(boots)) =
        serde_json::from_slice::<serde_json::Value>(&out.stdout)
    else {
        return Ok(());
    };
    for b in boots {
        let id = b.get("boot_id").and_then(|v| v.as_str());
        let first = b.get("first_entry").and_then(|v| v.as_i64());
        let last = b.get("last_entry").and_then(|v| v.as_i64());
        if let (Some(id), Some(first), Some(last)) = (id, first, last) {
            store.add_boot(id, first / 1_000_000, last / 1_000_000)?;
        }
    }
    Ok(())
}

/// The fields `classify` uses, so journalctl sends nothing else.
const FIELDS: &str = "MESSAGE,MESSAGE_ID,_TRANSPORT,SYSLOG_IDENTIFIER,UNIT,USER_UNIT,COREDUMP_EXE,COREDUMP_COMM,COREDUMP_SIGNAL_NAME,SLEEP,_BOOT_ID";

/// New journal entries since the last scan (by cursor). Returns a note if
/// only the user's own journal could be read.
fn read_journal(store: &mut Store, found: &mut Vec<Event>) -> Result<Option<String>, String> {
    let mut cmd = Command::new("journalctl");
    cmd.args(["-o", "json", "--no-pager", "--output-fields", FIELDS]);
    if let Some(cursor) = store.get("journal_cursor").filter(|c| !c.is_empty()) {
        cmd.arg(format!("--after-cursor={cursor}"));
    }
    cmd.args(journal::MATCHES)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let Ok(mut child) = cmd.spawn() else {
        return Ok(Some(
            "journalctl isn't available, so crashes and kernel problems can't be read.".into(),
        ));
    };
    let mut stderr = child.stderr.take().expect("piped stderr");
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });
    let mut cursor = None;
    for line in BufReader::new(child.stdout.take().expect("piped stdout")).lines() {
        let Ok(line) = line else { break };
        let Some(entry) = Entry::parse(&line) else {
            continue;
        };
        if let Some(c) = entry.cursor() {
            cursor = Some(c.to_string());
        }
        let at = entry.at().unwrap_or(0);
        match journal::classify(&entry) {
            Some(Found::Event(e)) => found.push(e),
            Some(Found::KernelVersion { boot, version }) => {
                store.set_kernel(&boot, &version, at)?
            }
            Some(Found::CleanShutdown { boot }) => store.mark_clean(&boot, at)?,
            None => {}
        }
    }
    let _ = child.wait();
    let stderr = err_reader.join().unwrap_or_default();
    if let Some(c) = cursor {
        store.set("journal_cursor", &c)?;
    }
    Ok(stderr
        .contains("not seeing messages from other users and the system")
        .then(|| {
            "Only your own logs can be read, so system crashes, failed services and kernel problems \
             are missing. To include them, add yourself to the adm group (sudo usermod -aG adm $USER) \
             and sign in again."
                .to_string()
        }))
}

type Parser = fn(&str, &dyn Fn(NaiveDateTime) -> Option<Ts>) -> Vec<Event>;

/// A package log and its rotated copies (dpkg's, apt's). Compressed copies
/// don't change, so each is read once; `state` remembers which.
fn read_logs(
    store: &mut Store,
    found: &mut Vec<Event>,
    dir: &str,
    name: &str,
    state: &str,
    parse: Parser,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut seen: HashSet<String> = store
        .get(state)
        .map(|v| v.split('\n').map(str::to_string).collect())
        .unwrap_or_default();
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(name))
        })
        .collect();
    paths.sort();
    for path in paths {
        let file = path.to_string_lossy().to_string();
        let gz = file.ends_with(".gz");
        let tag = format!(
            "{file} {}",
            std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0)
        );
        if gz && seen.contains(&tag) {
            continue;
        }
        if let Some(text) = read_text(&path, gz) {
            found.extend(parse(&text, &local_to_utc));
            if gz {
                seen.insert(tag);
            }
        }
    }
    let list: Vec<String> = seen.into_iter().collect();
    let _ = store.set(state, &list.join("\n"));
}

fn read_text(path: &Path, gz: bool) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    if gz {
        flate2::read::MultiGzDecoder::new(file)
            .read_to_string(&mut text)
            .ok()?;
    } else {
        BufReader::new(file).read_to_string(&mut text).ok()?;
    }
    Some(text)
}

/// Apport's crash reports that this user may read (their own programs').
/// Only the start of each is read: the rest is the core dump.
fn read_apport(found: &mut Vec<Event>) {
    let Ok(dir) = std::fs::read_dir("/var/crash") else {
        return;
    };
    for entry in dir.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("crash") {
            continue;
        }
        let Ok(file) = std::fs::File::open(&path) else {
            continue;
        };
        let mut head = Vec::new();
        if file.take(64 * 1024).read_to_end(&mut head).is_ok()
            && let Some(e) = apport::parse(&String::from_utf8_lossy(&head), &local_to_utc)
        {
            found.push(e);
        }
    }
}

/// For new crashes and failures, which package the program or service
/// comes from (`dpkg-query -S`), so its updates rank first as suspects.
fn find_packages(store: &mut Store, events: &mut [Event]) {
    for e in events.iter_mut().filter(|e| e.package.is_none()) {
        let path = match e.kind {
            Kind::AppCrash if e.subject.starts_with('/') => Some(e.subject.clone()),
            Kind::ServiceFailed => unit_file(&e.subject),
            _ => None,
        };
        let Some(path) = path else { continue };
        let cached = store.get(&format!("owner {path}"));
        let owner = match cached {
            Some(owner) => owner,
            None => {
                let owner = owner_of(&path).unwrap_or_default();
                let _ = store.set(&format!("owner {path}"), &owner);
                owner
            }
        };
        if !owner.is_empty() {
            e.package = Some(owner.clone());
            let _ = store.set_package(&e.key, &owner);
        }
    }
}

fn owner_of(path: &str) -> Option<String> {
    let out = Command::new("dpkg-query")
        .args(["-S", path])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    // "firefox: /usr/lib/firefox/firefox" or "libfoo1:amd64: /usr/lib/..."
    let line = text.lines().find(|l| !l.starts_with("diversion"))?;
    let package = line.split(": ").next()?.split(',').next()?.trim();
    let package = package.split(':').next()?;
    (!package.is_empty()).then(|| package.to_string())
}

/// The file a service is defined in, asking the system manager and then
/// the user's.
fn unit_file(unit: &str) -> Option<String> {
    for scope in [None, Some("--user")] {
        let mut cmd = Command::new("systemctl");
        cmd.args(scope)
            .args(["show", "-p", "FragmentPath", "--value", unit]);
        if let Ok(out) = cmd.stderr(Stdio::null()).output() {
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !path.is_empty() {
                return Some(path);
            }
        }
    }
    None
}
