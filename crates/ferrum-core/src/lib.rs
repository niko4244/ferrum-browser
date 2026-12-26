//! Ferrum browser engine.
//!
//! The engine is a from-scratch, dependency-light browser core written in Rust:
//! HTTP(S) fetching, an html5ever-backed DOM, a CSS cascade, a block/inline
//! layout engine, a software rasterizer, and inline JavaScript through Boa.

pub mod browser;
pub mod css;
pub mod dom;
pub mod engine;
pub mod error;
pub mod js;
pub mod layout;
pub mod render;

pub use browser::{Bookmark, Browser, HistoryEntry, Tab};
pub use engine::{Engine, EngineConfig, Page};
pub use error::BrowserError;
pub use layout::LinkArea;
