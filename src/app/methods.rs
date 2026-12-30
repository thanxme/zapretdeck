//! App methods grouped by responsibility.
//!
//! The App struct and its message/action types stay in pp.rs; the methods
//! live here so each file covers one area (construction, logging, cleanup,
//! notifications, WinDivert hiding, tray/window handling).

use super::*;

mod hide;
mod lifecycle;
mod logs;
mod new_app;
mod notices;
mod notify;
mod window;
