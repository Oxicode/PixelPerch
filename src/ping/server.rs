//! The DNS server to ask, kept in `data\\ping.json`.

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{config, kept, log};

/// Cloudflare's: near everyone, and it answers.
pub const USUAL: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    server: Ipv4Addr,
}

impl Default for Kept {
    fn default() -> Self {
        Kept { server: USUAL }
    }
}

pub fn file() -> PathBuf {
    config::data_dir().join("ping.json")
}

pub fn load(file: &Path) -> Ipv4Addr {
    kept::load::<Kept>(file).server
}

pub fn save(file: &Path, server: Ipv4Addr) {
    if let Err(e) = kept::save(file, &Kept { server }) {
        log::debug(&format!("ping: the server couldn't be saved: {e}"));
    }
}

/// The address typed; nothing typed means the usual one. None:
/// not an address that can be asked.
pub fn typed(text: &str) -> Option<Ipv4Addr> {
    let text = text.trim();
    if text.is_empty() {
        return Some(USUAL);
    }
    text.parse().ok().filter(|a: &Ipv4Addr| !a.is_unspecified() && !a.is_broadcast() && !a.is_multicast())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_taken_and_nothing_brings_the_usual_one_back() {
        assert_eq!(typed(" 9.9.9.9 "), Some(Ipv4Addr::new(9, 9, 9, 9)));
        assert_eq!((typed(""), typed("  ")), (Some(USUAL), Some(USUAL)));
    }

    #[test]
    fn what_cant_be_asked_is_refused() {
        for t in ["9.9.9", "256.1.1.1", "dns.google", "::1", "0.0.0.0", "255.255.255.255", "224.0.0.1"] {
            assert_eq!(typed(t), None, "{t}");
        }
    }

    #[test]
    fn the_server_is_kept_and_a_damaged_file_gives_the_usual_one() {
        let f = kept::test_file("ping-server");
        assert_eq!(load(&f), USUAL);
        let mine = Ipv4Addr::new(8, 8, 8, 8);
        save(&f, mine);
        assert_eq!(load(&f), mine);
        std::fs::write(&f, "{\"server\": \"x\"}").unwrap();
        assert_eq!(load(&f), USUAL);
    }
}
