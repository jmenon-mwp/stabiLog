//! stabiLog: a reliability monitor for Linux. It keeps a timeline of what
//! changed on the system (packages, kernels) and what went wrong (crashes,
//! failed services, kernel and graphics faults, failed suspends, unexpected
//! shutdowns), and for each recurring problem shows what changed just
//! before it started.

mod autostart;
mod collect;
mod font;
mod icon;
mod model;
mod store;
mod tray;
mod window;

use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::model::Model;
use crate::store::Store;

#[derive(Parser)]
#[command(
    name = "stabilog",
    version,
    about = "A reliability monitor for Linux: what changed, what broke, and since when."
)]
struct Cli {
    /// The history database (default: ~/.local/share/stabilog/stabilog.db).
    #[arg(long, global = true)]
    db: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show the icon in the notification area, watch the logs and notify
    /// about new problems (the default).
    Tray,
    /// Open the stabiLog window.
    Window {
        /// Show made-up history instead of this computer's.
        #[arg(long)]
        demo: bool,
        /// Open on this problem (its number from `issues`).
        #[arg(long)]
        issue: Option<usize>,
        /// Open on this day (YYYY-MM-DD) of the last 90.
        #[arg(long)]
        day: Option<chrono::NaiveDate>,
    },
    /// Read the logs now and list what's new.
    Scan,
    /// List recurring problems and what changed before each started.
    Issues {
        #[arg(long)]
        demo: bool,
    },
    /// Print a summary of one problem (its number from `issues`), for a bug report.
    Report {
        number: usize,
        #[arg(long)]
        demo: bool,
    },
    /// Start the tray icon when you sign in, or stop doing so.
    Autostart {
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
}

fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(cli) {
        eprintln!("stabilog: {e}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<(), String> {
    refuse_root()?;
    let db = match cli.db {
        Some(p) => p,
        None => store::default_path()?,
    };
    match cli.command.unwrap_or(Cmd::Tray) {
        Cmd::Tray => tray::run(db),
        Cmd::Window { demo, issue, day } => window::run(db, demo, issue, day),
        Cmd::Scan => {
            let mut store = Store::open(&db)?;
            let scan = collect::scan(&mut store)?;
            if let Some(note) = &scan.note {
                println!("Note: {note}\n");
            }
            let problems: Vec<_> = scan.new.iter().filter(|e| e.kind.is_problem()).collect();
            let changes = scan.new.iter().filter(|e| e.kind.is_change()).count();
            println!(
                "{} new problem(s), {changes} new change(s).",
                problems.len()
            );
            for e in problems.iter().rev().take(20) {
                println!("  {}  {}", model::when(e.at), e.headline());
            }
            Ok(())
        }
        Cmd::Issues { demo } => {
            let m = load(&db, demo)?;
            if m.issues.is_empty() {
                println!("No problems recorded.");
            }
            for (n, issue) in m.issues.iter().enumerate() {
                println!(
                    "{:>3}. {}: {}, first {}, last {}",
                    n + 1,
                    issue.title(),
                    window::times(issue.count()).to_lowercase(),
                    model::when(issue.first),
                    model::when(issue.last)
                );
                for s in m.suspects(issue).iter().filter(|s| s.related).take(3) {
                    println!(
                        "       after: {} ({})",
                        m.events[s.event].headline(),
                        s.reasons.join("; ")
                    );
                }
            }
            Ok(())
        }
        Cmd::Report { number, demo } => {
            let m = load(&db, demo)?;
            let issue = number
                .checked_sub(1)
                .and_then(|i| m.issues.get(i))
                .ok_or(format!("there's no problem {number}: see stabilog issues"))?;
            print!("{}", m.report(issue));
            Ok(())
        }
        Cmd::Autostart { state } => autostart::set(state == "on"),
    }
}

fn load(db: &std::path::Path, demo: bool) -> Result<Model, String> {
    if demo {
        return Ok(Model::demo());
    }
    let mut store = Store::open(db)?;
    collect::scan(&mut store)?;
    Model::load(&store, collect::current_boot().as_deref())
}

/// stabiLog only reads logs; it never needs root, so it won't run as root.
fn refuse_root() -> Result<(), String> {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let euid = status
        .lines()
        .find_map(|l| l.strip_prefix("Uid:"))
        .and_then(|ids| ids.split_whitespace().nth(1));
    if euid == Some("0") {
        return Err("run stabiLog as your normal user, without sudo: it only reads logs.".into());
    }
    Ok(())
}
