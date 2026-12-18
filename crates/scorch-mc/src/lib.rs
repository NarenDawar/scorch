use std::path::PathBuf;

pub mod probe;
pub mod rcon;
pub mod server;

pub use rcon::{Packet, Rcon, decode_packet, encode_packet};
pub use server::McServer;

pub fn tools_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tools")
}
