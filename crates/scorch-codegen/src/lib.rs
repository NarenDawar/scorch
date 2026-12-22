pub mod cost;
mod early_copy;
mod early_index;
pub mod emit;
pub mod fuse;
pub mod isel;
pub mod layout;
pub mod liveness;
pub mod lower;
pub mod macroize;
pub mod macros;
pub mod names;
pub mod opt_lower;
pub mod peephole;
pub mod regalloc;
mod slots;

pub use lower::lower_module;
pub use names::Names;
