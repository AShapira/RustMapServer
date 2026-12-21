use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FilePolicy {
    protected_seats: usize,
    clients: Vec<Client>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Client {
    token_sha256: String,
    #[serde(default)]
    s63_cells: Vec<String>,
    #[serde(default)]
    s63_tiles: bool,
    #[serde(default)]
    s63_feature_info: bool,
}

#[derive(Clone, Default)]
pub struct Grant {
    pub cells: Vec<String>,
    pub tiles: bool,
    pub feature_info: bool,
    pub principal: [u8; 32],
}

pub struct Policy {
    clients: Vec<Grant>,
    pub seats: usize,
}

impl Policy {
    pub fn read(path: &Path) -> Result<Self, String> {
        let mut data = Vec::new();
        std::fs::File::open(path)
            .and_then(|f| f.take(1024 * 1024 + 1).read_to_end(&mut data))
            .map_err(|_| "cannot read access policy")?;
        if data.len() > 1024 * 1024 {
            return Err("access policy exceeds 1 MiB".into());
        }
        let file: FilePolicy = serde_json::from_slice(&data)
            .map_err(|err| format!("invalid access policy at line {}", err.line()))?;
        let mut seen = HashSet::new();
        let mut clients = Vec::new();
        for client in file.clients {
            let hash = client.token_sha256.as_bytes();
            if hash.len() != 64 || !hash.iter().all(u8::is_ascii_hexdigit) {
                return Err("token_sha256 must contain exactly 64 hexadecimal digits".into());
            }
            let mut principal = [0; 32];
            for (i, byte) in principal.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&client.token_sha256[2 * i..2 * i + 2], 16)
                    .map_err(|_| "invalid credential digest")?;
            }
            if !seen.insert(principal) {
                return Err("duplicate credential in access policy".into());
            }
            if !client.s63_cells.is_empty() && file.protected_seats == 0 {
                return Err("a protected cell grant requires at least one seat".into());
            }
            let mut cells = client.s63_cells;
            cells.sort();
            cells.dedup();
            clients.push(Grant {
                principal,
                cells,
                tiles: client.s63_tiles,
                feature_info: client.s63_feature_info,
            });
        }
        if clients.is_empty() {
            return Err("access policy has no clients".into());
        }
        Ok(Self {
            clients,
            seats: file.protected_seats,
        })
    }

    pub fn validate_cells(&self, available: &[&str]) -> Result<(), String> {
        if self
            .clients
            .iter()
            .flat_map(|grant| &grant.cells)
            .any(|id| !available.contains(&id.as_str()))
        {
            return Err("access policy names a cell outside the S-63 test exchange".into());
        }
        Ok(())
    }

    pub fn authenticate(&self, header: Option<&str>) -> Option<Grant> {
        let (scheme, token) = header?.split_once(' ')?;
        if !scheme.eq_ignore_ascii_case("bearer")
            || token.is_empty()
            || token.contains(char::is_whitespace)
        {
            return None;
        }
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        self.clients
            .iter()
            .find(|g| bool::from(g.principal.ct_eq(&digest)))
            .cloned()
    }
}

/// Individual user credentials hold a seat between successive GIS requests.
/// Long running responses keep the seat until their renderer releases it.
#[derive(Default)]
pub struct Seats(HashMap<[u8; 32], (Instant, usize)>);

impl Seats {
    pub fn acquire(&mut self, user: [u8; 32], cap: usize, now: Instant) -> bool {
        self.0.retain(|_, (last, active)| {
            *active > 0 || now.duration_since(*last) < Duration::from_secs(120)
        });
        if !self.0.contains_key(&user) && self.0.len() >= cap {
            return false;
        }
        let entry = self.0.entry(user).or_insert((now, 0));
        entry.0 = now;
        entry.1 += 1;
        true
    }

    pub fn release(&mut self, user: [u8; 32]) {
        if let Some((last, active)) = self.0.get_mut(&user) {
            *last = Instant::now();
            *active = active.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_and_inflight_seats() {
        let mut seats = Seats::default();
        let now = Instant::now();
        assert!(seats.acquire([0; 32], 1, now));
        assert!(!seats.acquire([1; 32], 1, now + Duration::from_secs(130)));
        seats.release([0; 32]);
        assert!(!seats.acquire([1; 32], 1, Instant::now()));
        assert!(seats.acquire([1; 32], 1, Instant::now() + Duration::from_secs(121)));
    }
}
