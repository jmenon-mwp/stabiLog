//! stabiLog's core: turning system logs into one timeline of changes and
//! problems, and working out which changes came just before a problem
//! started. Nothing here reads files or runs commands; the app hands it text
//! and gets events back, so all of it is tested with sample logs.

pub mod analysis;
pub mod apport;
pub mod apt;
pub mod debver;
pub mod demo;
pub mod dpkg;
pub mod event;
pub mod journal;
pub mod report;

pub use event::{Boot, Event, Group, Kind, Ts};
