//! Native Iced desktop client for `quack` (docs/plan/15-desktop-client.md).
//!
//! This crate is a fourth client of the Op/Event protocol, like the TUI, `exec` and
//! ACP. [`app`] drives the native interface, receiving updates from workspace
//! engines through an Iced subscription in [`bridge`].
//!
//! - [`registry`]: one engine per tab, opened on a folder, with a duplicate-session
//!   guard and a clean shutdown on close.
//! - [`coalesce`]: the 16 ms delta coalescer that merges streaming text events before
//!   sending them to the app.
//! - [`appinfo`]: the `AppInfo` snapshot sent at tab start and after a
//!   config reload, the same static facts the TUI gathers in `AppInfo::from_config`.
//! - [`recent`]: recently opened folders, persisted in the user data dir.

pub mod app;
pub mod appinfo;
pub mod assets;
pub mod bridge;
pub mod coalesce;
pub mod commands;
pub mod desktop;
pub mod domain;
pub mod highlight;
pub mod hooks_ui;
pub mod icons;
pub mod messages;
#[cfg(feature = "path-env")]
pub mod path_env;
pub mod recent;
pub mod registry;
pub mod session;
pub mod tabs;
pub mod theme;
pub mod views;
pub mod widgets;

pub use appinfo::AppInfo;
pub use coalesce::DeltaCoalescer;
pub use highlight::{HighlightSpan, highlight_code};
pub use recent::{RecentFolder, RecentFolders};
pub use registry::{OpenError, Payload, Registry, Sink, TabId, TabMessage, WorkspaceSymbol};
pub use tabs::{LaunchTarget, OpenTabsStore, ParsedLaunch, SavedTab, StartupPayload};
