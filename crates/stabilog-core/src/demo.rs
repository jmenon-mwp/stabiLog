//! Made-up history for trying stabiLog out (`stabilog window --demo`) and
//! for screenshots: two months on a laptop where a kernel update broke
//! suspend and a browser update brought crashes. None of it comes from a
//! real machine.

use crate::event::{Boot, Event, Kind, Ts};

const DAY: Ts = 86_400;
const HOUR: Ts = 3_600;

/// The demo's events and boots, ending at `now`.
pub fn history(now: Ts) -> (Vec<Event>, Vec<Boot>) {
    let start = now - now.rem_euclid(DAY) - 60 * DAY; // midnight UTC, 60 days ago
    let at = |day: i64, hour: i64| start + day * DAY + hour * HOUR;
    let mut events = Vec::new();

    // Boots: one every two days, the kernel changing on day 39.
    let mut boots = Vec::new();
    let mut day = 0;
    while day < 60 {
        let kernel = if day < 39 {
            "7.0.0-54-generic"
        } else {
            "7.0.0-56-generic"
        };
        // Three boots after the kernel change end in a freeze.
        let clean = !matches!(day, 44 | 50 | 54);
        let last = if day + 2 >= 60 {
            now
        } else {
            at(day + 2, 0) - HOUR
        };
        boots.push(Boot {
            id: format!("demo-boot-{day:02}"),
            first: at(day, 8),
            last,
            kernel: Some(kernel.into()),
            clean,
            current: day + 2 >= 60,
        });
        day += 2;
    }
    let boot_of = |t: Ts| {
        boots
            .iter()
            .rev()
            .find(|b| b.first <= t)
            .map(|b| b.id.clone())
    };

    // Routine updates.
    for d in [3, 10, 17, 24, 31, 45, 52] {
        change(
            &mut events,
            at(d, 9),
            Kind::Upgraded,
            "libsqlite3-0",
            Some("3.46.1-9"),
            Some("3.46.1-10"),
        );
        change(
            &mut events,
            at(d, 9),
            Kind::Upgraded,
            "vim-common",
            Some("2:9.1.0016-1"),
            Some("2:9.1.0016-2"),
        );
        change(
            &mut events,
            at(d, 9),
            Kind::Upgraded,
            "rsync",
            Some("3.2.7-1"),
            Some("3.2.8-1"),
        );
    }
    change(
        &mut events,
        at(26, 10),
        Kind::Upgraded,
        "mesa-vulkan-drivers",
        Some("25.2.8-1"),
        Some("25.3.1-1"),
    );
    change(
        &mut events,
        at(26, 10),
        Kind::Upgraded,
        "libgl1-mesa-dri",
        Some("25.2.8-1"),
        Some("25.3.1-1"),
    );
    change(
        &mut events,
        at(37, 20),
        Kind::Installed,
        "linux-image-7.0.0-56-generic",
        None,
        Some("7.0.0-56.56"),
    );
    change(
        &mut events,
        at(37, 20),
        Kind::Installed,
        "linux-modules-7.0.0-56-generic",
        None,
        Some("7.0.0-56.56"),
    );
    change(
        &mut events,
        at(37, 20),
        Kind::Upgraded,
        "linux-firmware",
        Some("20261020.git1a2b-0ubuntu1"),
        Some("20261118.git3c4d-0ubuntu1"),
    );
    change(
        &mut events,
        at(47, 13),
        Kind::Upgraded,
        "firefox",
        Some("146.0.1-1"),
        Some("147.0-1"),
    );
    change(
        &mut events,
        at(56, 12),
        Kind::Installed,
        "gimp",
        None,
        Some("3.0.4-1"),
    );

    // Problems.
    let crash = |events: &mut Vec<Event>, t: Ts, signal: &str| {
        let i = add(
            events,
            t,
            Kind::AppCrash,
            "/usr/lib/firefox/firefox",
            &format!(
                "{signal}: Process {} (firefox) of user 1000 dumped core.",
                4000 + t % 1000
            ),
        );
        events[i].package = Some("firefox".into());
    };
    for (d, h) in [
        (48, 11),
        (49, 15),
        (51, 10),
        (51, 16),
        (54, 9),
        (57, 14),
        (59, 10),
    ] {
        crash(&mut events, at(d, h), "SIGSEGV");
    }
    for d in [40, 42, 46, 50, 53, 58] {
        add(
            &mut events,
            at(d, 18),
            Kind::SuspendFailed,
            "suspend",
            "PM: Some devices failed to suspend, or early wake event detected",
        );
    }
    for d in [41, 52] {
        add(
            &mut events,
            at(d, 21),
            Kind::GpuFault,
            "amdgpu",
            "amdgpu 0000:03:00.0: amdgpu: GPU reset begin!",
        );
    }
    add(
        &mut events,
        at(14, 8),
        Kind::ServiceFailed,
        "cups.service",
        "cups.service: Failed with result 'exit-code'.",
    );
    add(
        &mut events,
        at(33, 15),
        Kind::OutOfMemory,
        "chrome",
        "Out of memory: Killed process 8123 (chrome)",
    );
    for d in [5, 19, 44] {
        add(
            &mut events,
            at(d, 9),
            Kind::KernelWarning,
            "drivers/net/wireless/intel/iwlwifi/fw/dbg.c iwl_fw_dbg_collect [iwlwifi]",
            "WARNING: CPU: 2 PID: 611 at drivers/net/wireless/intel/iwlwifi/fw/dbg.c:2921 iwl_fw_dbg_collect+0x5a/0x70 [iwlwifi]",
        );
    }
    for d in (1..60).step_by(3) {
        add(&mut events, at(d, 23), Kind::Slept, "suspend", "");
    }
    for e in &mut events {
        if e.boot.is_none() && e.kind.is_problem() {
            e.boot = boot_of(e.at);
        }
    }
    (events, boots)
}

fn add(events: &mut Vec<Event>, t: Ts, kind: Kind, subject: &str, detail: &str) -> usize {
    let mut e = Event::new(format!("demo {}", events.len() + 1), t, kind, subject);
    e.detail = detail.into();
    events.push(e);
    events.len() - 1
}

fn change(
    events: &mut Vec<Event>,
    t: Ts,
    kind: Kind,
    package: &str,
    old: Option<&str>,
    new: Option<&str>,
) {
    let i = add(events, t, kind, package, "");
    events[i].old = old.map(str::to_string);
    events[i].new = new.map(str::to_string);
    events[i].package = Some(package.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{boot_events, issues, merge, suspects};

    #[test]
    fn the_demo_tells_its_two_stories() {
        let now = 1_796_085_724;
        let (mut events, boots) = history(now);
        events.extend(boot_events(&boots));
        let events = merge(events);
        assert!(events.iter().all(|e| e.at <= now));
        let date_of = |t: Ts| chrono::DateTime::from_timestamp(t, 0).unwrap().date_naive();
        let issues = issues(&events, &date_of);
        let titles: Vec<String> = issues.iter().map(|i| i.title()).collect();
        let find = |title: &str| {
            issues
                .iter()
                .find(|i| i.title() == title)
                .unwrap_or_else(|| panic!("{title} not in {titles:?}"))
        };

        let firefox = find("firefox crashes");
        let s = suspects(&events, &boots, firefox);
        assert_eq!(events[s[0].event].subject, "firefox");

        let suspend = find("Suspend fails");
        let s = suspects(&events, &boots, suspend);
        assert_eq!(events[s[0].event].kind, Kind::KernelChanged);
        assert_eq!(find("Unexpected shutdowns").count(), 3);
    }
}
