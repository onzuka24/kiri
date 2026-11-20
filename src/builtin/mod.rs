//! Features built into the editor that Neovim leaves to plugins or to its
//! Lua runtime. One module each; `editor.rs` calls them through a few hooks,
//! and their keys are mappings to `<Plug>(kiri-…)` names (see `map.rs`).

pub mod brainfog;
pub mod comment;
pub mod diffview;
pub mod explorer;
pub mod fogofwar;
pub mod gaslight;
pub mod git;
pub mod highlight;
pub mod ime;
pub mod quickfix;
