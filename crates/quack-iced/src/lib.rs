//! Native Rust desktop client for `quack` built with `iced`.
//!
//! Reuses `quack-gui`'s pure-Rust engine bridge (`Registry`, `AppInfo`,
//! `DeltaCoalescer`, `RecentFolders`, `OpenTabsStore`) and shared self-hosted
//! Field Guide assets while rendering natively through `iced 0.14`.

pub mod app;
pub mod assets;
pub mod bridge;
pub mod domain;
pub mod icons;
pub mod messages;
pub mod session;
pub mod theme;
pub mod views;
pub mod widgets;
