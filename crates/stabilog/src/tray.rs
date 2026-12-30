//! `stabilog tray`: the icon in the notification area. It reads the logs
//! every few minutes, shows the stability index (the icon's color and its
//! tooltip) and the latest problems (its menu), and sends a desktop
//! notification when a new problem appears. Clicking it opens the window.

use std::collections::HashMap;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::Duration;

use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, StandardItem, Submenu};
use ksni::{MenuItem, Status};
use stabilog_core::Event;
use zbus::Connection;

use crate::autostart;
use crate::collect;
use crate::icon;
use crate::model::{self, Model};
use crate::store::Store;

/// How often the logs are read.
const EVERY: Duration = Duration::from_secs(5 * 60);

enum Msg {
    ScanNow,
}

struct Tray {
    db: PathBuf,
    index: f64,
    summary: String,
    recent: Vec<String>,
    notify: bool,
    autostart: bool,
    tx: Sender<Msg>,
}

impl Tray {
    fn status_line(&self) -> String {
        format!("Stability {:.1} of 10", self.index)
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "stabilog".into()
    }

    fn title(&self) -> String {
        "stabiLog".into()
    }

    fn status(&self) -> Status {
        Status::Active
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let color = icon::color_for(self.index);
        [22, 32, 48]
            .into_iter()
            .map(|size| ksni::Icon {
                width: size,
                height: size,
                data: icon::pixmap(size, color),
            })
            .collect()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: format!("stabiLog: {}", self.status_line()),
            description: self.summary.clone(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32, _token: Option<String>) {
        open_window(&self.db);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let label = |text: String| -> MenuItem<Self> {
            StandardItem {
                label: text,
                enabled: false,
                ..Default::default()
            }
            .into()
        };
        let mut menu = vec![
            label(self.status_line()),
            label(self.summary.clone()),
            MenuItem::Separator,
        ];
        menu.push(
            StandardItem {
                label: "Open stabiLog".into(),
                activate: Box::new(|this: &mut Self, _| open_window(&this.db)),
                ..Default::default()
            }
            .into(),
        );
        let recent: Vec<MenuItem<Self>> = if self.recent.is_empty() {
            vec![label("None recorded".into())]
        } else {
            self.recent.iter().map(|r| label(r.clone())).collect()
        };
        menu.push(
            Submenu {
                label: "Latest problems".into(),
                submenu: recent,
                ..Default::default()
            }
            .into(),
        );
        menu.push(MenuItem::Separator);
        menu.push(
            StandardItem {
                label: "Check the logs now".into(),
                activate: Box::new(|this: &mut Self, _| {
                    let _ = this.tx.send(Msg::ScanNow);
                }),
                ..Default::default()
            }
            .into(),
        );
        menu.push(
            CheckmarkItem {
                label: "Notify me about new problems".into(),
                checked: self.notify,
                activate: Box::new(|this: &mut Self, _| {
                    this.notify = !this.notify;
                    if let Ok(mut store) = Store::open(&this.db) {
                        let _ = store.set("notify", if this.notify { "on" } else { "off" });
                    }
                }),
                ..Default::default()
            }
            .into(),
        );
        menu.push(
            CheckmarkItem {
                label: "Start at sign-in".into(),
                checked: self.autostart,
                activate: Box::new(|this: &mut Self, _| {
                    if autostart::set(!this.autostart).is_ok() {
                        this.autostart = autostart::is_on();
                    }
                }),
                ..Default::default()
            }
            .into(),
        );
        menu.push(MenuItem::Separator);
        menu.push(
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|_, _| std::process::exit(0)),
                ..Default::default()
            }
            .into(),
        );
        menu
    }
}

/// The window, as its own process.
fn open_window(db: &std::path::Path) {
    if let Ok(me) = std::env::current_exe() {
        let _ = std::process::Command::new(me)
            .arg("--db")
            .arg(db)
            .arg("window")
            .spawn();
    }
}

fn uid() -> String {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("Uid:"))
                .and_then(|ids| ids.split_whitespace().next())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "0".into())
}

pub fn run(db: PathBuf) -> Result<(), String> {
    // One tray per user: a second one finds this name taken.
    let name = SocketAddr::from_abstract_name(format!("stabilog-tray-{}", uid()))
        .map_err(|e| e.to_string())?;
    let _only_one = UnixListener::bind_addr(&name)
        .map_err(|_| "the tray icon is already running.".to_string())?;

    let mut store = Store::open(&db)?;
    // Problems from before the tray first ran are history, not news.
    let watch_since: i64 = match store.get("watch_since").and_then(|v| v.parse().ok()) {
        Some(t) => t,
        None => {
            let now = model::now();
            store.set("watch_since", &now.to_string())?;
            now
        }
    };
    let (tx, rx) = mpsc::channel();
    let handle = Tray {
        db: db.clone(),
        index: 10.0,
        summary: "Reading the logs…".into(),
        recent: Vec::new(),
        notify: store.get("notify").as_deref() != Some("off"),
        autostart: autostart::is_on(),
        tx,
    }
    .spawn()
    .map_err(|e| format!("could not show the tray icon: {e}"))?;
    let session = zbus::block_on(Connection::session()).ok();

    loop {
        match collect::scan(&mut store) {
            Ok(scan) => {
                let model = Model::load(&store, collect::current_boot().as_deref())?;
                let fresh: Vec<&Event> = scan
                    .new
                    .iter()
                    .filter(|e| e.kind.is_problem() && e.at >= watch_since)
                    .collect();
                let notify = handle
                    .update(|t| {
                        t.index = model.index_now();
                        t.summary = summary(&model);
                        t.recent = model
                            .recent_problems(8)
                            .iter()
                            .map(|e| format!("{}  {}", model::when(e.at), e.headline()))
                            .collect();
                        t.notify
                    })
                    .unwrap_or(false);
                if notify && !fresh.is_empty() {
                    let (title, body) = notification(&model, &fresh);
                    send_notification(&session, &title, &body, model.index_now());
                }
            }
            Err(e) => {
                handle.update(|t| t.summary = format!("Couldn't read the logs: {e}"));
            }
        }
        match rx.recv_timeout(EVERY) {
            Ok(Msg::ScanNow) | Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

/// The tooltip's second line: this week's problems.
fn summary(model: &Model) -> String {
    let counts = model.recent_counts(7);
    if counts.is_empty() {
        return "No problems in the last 7 days".into();
    }
    let parts: Vec<String> = counts
        .iter()
        .take(3)
        .map(|(kind, n)| format!("{n} × {}", kind.label().to_lowercase()))
        .collect();
    format!("Last 7 days: {}", parts.join(", "))
}

/// A notification's title and body for new problems: for one, how often it
/// has happened and what changed before it started; for several, a list.
fn notification(model: &Model, fresh: &[&Event]) -> (String, String) {
    if let [e] = fresh {
        let issue = model
            .issues
            .iter()
            .find(|i| i.kind == e.kind && i.subject == e.subject);
        let mut body = Vec::new();
        if let Some(issue) = issue {
            if issue.count() == 1 {
                body.push("The first time stabiLog has seen this.".to_string());
            } else {
                body.push(format!(
                    "{} times since {}.",
                    issue.count(),
                    model::when(issue.first)
                ));
                if let Some(s) = model.suspects(issue).into_iter().find(|s| s.related) {
                    body.push(format!(
                        "Started after: {}.",
                        model.events[s.event].headline()
                    ));
                }
            }
        }
        if !e.detail.is_empty() {
            body.push(e.detail.chars().take(160).collect());
        }
        return (e.headline(), body.join("\n"));
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    for e in fresh {
        *counts.entry(e.headline()).or_default() += 1;
    }
    let mut lines: Vec<(String, usize)> = counts.into_iter().collect();
    lines.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let body: Vec<String> = lines
        .iter()
        .take(5)
        .map(|(h, n)| {
            if *n > 1 {
                format!("{h} ({n} times)")
            } else {
                h.clone()
            }
        })
        .collect();
    (format!("{} new problems", fresh.len()), body.join("\n"))
}

/// Notification bodies may be read as markup: show log text as plain text.
fn plain(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A desktop notification (org.freedesktop.Notifications), local D-Bus only.
fn send_notification(session: &Option<Connection>, title: &str, body: &str, index: f64) {
    let Some(conn) = session else { return };
    let hints: HashMap<&str, zbus::Variant<'_>> = HashMap::new();
    let urgent_icon = if index < 5.0 {
        "dialog-error"
    } else {
        "dialog-warning"
    };
    let _ = zbus::block_on(conn.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(
            "stabiLog",
            0u32,
            urgent_icon,
            plain(title),
            plain(body),
            Vec::<&str>::new(),
            hints,
            10_000i32,
        ),
    ));
}
