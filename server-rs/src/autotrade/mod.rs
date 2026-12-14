pub mod analytics;
pub mod bots;
pub mod dca;
pub mod entry_timing;
pub mod executor;
pub mod exposure;
pub mod extractors;
mod intraday;
pub mod multi_daytrade;
pub mod notifier;
pub mod protections;
pub mod rebalance;
pub mod rotation;
pub mod routes;
pub mod scalp;
pub mod scheduler;
pub mod semi;
pub mod telegram;
pub mod webhook;

use sha2::{Digest, Sha256};

pub fn sha256_hex32(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    let mut out = String::with_capacity(32);
    for b in &digest[..16] {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}
