//! kiri — a Vim-compatible modal text editor.
//!
//! The core (`editor`, `buffer`, `motion`, `parser`, `ex`, `search`) has no
//! terminal dependency; `render` draws it and `rpc` exposes it to programs.

pub mod autocmd;
pub mod buffer;
pub mod deepfog;
pub mod diff;
pub mod builtin;
pub mod editor;
pub mod fold;
pub mod format;
pub mod jumps;
pub mod ex;
pub mod key;
pub mod map;
pub mod mist;
pub mod motion;
pub mod parser;
pub mod popup;
pub mod register;
pub mod render;
pub mod rpc;
pub mod search;
pub mod server;
pub mod settings;
pub mod syntax;
pub mod tabpage;
pub mod undo;
pub mod vblock;
pub mod window;
pub mod wrap;
