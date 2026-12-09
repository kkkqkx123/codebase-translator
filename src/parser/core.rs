//! Core extraction utilities
//!
//! This module provides string/comment cleaning utilities that are shared
//! across the parser (the coordinator and custom regex/state-machine matchers).

pub mod string_processor;

pub use string_processor::{CommentType, StringProcessor};
