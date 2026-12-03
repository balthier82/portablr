//! Toolkit-independent application logic.
//!
//! Nothing in this module touches GTK, which keeps the business rules easy to
//! test and lets the UI layer stay a thin presentation shell on top of it.

pub mod arch;
pub mod cache;
pub mod catalog;
pub mod categories;
pub mod desktop_entry;
pub mod download;
pub mod error;
pub mod hash;
pub mod html;
pub mod i18n;
pub mod integration;
pub mod launcher;
pub mod library;
pub mod origins;
pub mod paths;
pub mod releases;
pub mod runtime;
pub mod settings;
pub mod update_info;
pub mod updates;
pub mod window_state;
pub mod zsync;
