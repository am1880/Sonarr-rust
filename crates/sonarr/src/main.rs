//! Sonarr binary: startup, configuration and wiring.

mod config;

fn main() {
    println!("sonarr {}", env!("CARGO_PKG_VERSION"));
}
