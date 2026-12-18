//! The chos desktop: windows, taskbar, start menu and apps.
//!
//! All of it runs on the GPU. The same code also runs on the processor, but only
//! in tests.
//!
//! - [`behave::event`] changes the [`state::State`] when something happens. Every
//!   decision is made there.
//! - [`layout::layout`] turns the state into a [`list::List`] of shapes.
//! - [`shade::shade`] gives the colour of one pixel. The GPU does this for every
//!   pixel at once.
//!
//! To add an app, see [`apps`].
#![allow(dead_code)]

pub mod agenda;
pub mod apps;
pub mod art;
pub mod ask;
pub mod behave;
pub mod buffer;
pub mod canvas;
pub mod chance;
pub mod clipboard;
pub mod control;
pub mod dates;
pub mod decimal;
pub mod deflate;
pub mod draw;
pub mod event;
pub mod field;
pub mod font;
pub mod form;
pub mod geom;
pub mod guard;
pub mod icon;
pub mod ics;
pub mod inflate;
pub mod jobs;
pub mod layout;
pub mod list;
pub mod listing;
pub mod lists;
pub mod machine;
pub mod metrics;
pub mod notices;
pub mod orders;
pub mod page;
pub mod parts;
pub mod picker;
pub mod pictures;
pub mod place;
pub mod png;
pub mod prefs;
pub mod shade;
pub mod shelf;
pub mod start;
pub mod state;
pub mod storm;
pub mod table;
pub mod theme;
pub mod tile;
pub mod toolbar;
pub mod windows;
pub mod words;
pub mod zones;
