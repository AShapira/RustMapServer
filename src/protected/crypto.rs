//! S-63 data-client primitives used only after selecting the IHO test profile.

use blowfish::cipher::{BlockDecrypt, KeyInit};
use blowfish::Blowfish;
use chrono::NaiveDate;
use dsa::signature::hazmat::PrehashVerifier;
use dsa::{BigUint, Components, Signature, VerifyingKey};
use sha1::{Digest, Sha1};
use std::io::Cursor;
use zeroize::{Zeroize, Zeroizing};

use super::read_bounded;

const INVALID_PERMIT: &str = "SSE 13: invalid cell permit or permit for a different installation";
const INVALID_SIGNATURE: &str = "SSE 24: invalid S-63 signature format";

pub(super) struct Permit {
    pub(super) expires: NaiveDate,
    keys: Zeroizing<[[u8; 5]; 2]>,
}

impl Permit {
    pub(super) fn parse(record: &str, hw_id: &[u8; 5]) -> Result<(String, Self), String> {
        if record.len() != 64 || !record.is_ascii() {
            return Err("SSE 12: invalid cell permit format".into());
        }
        let id = &record[..8];
        if !id
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        {
            return Err("SSE 12: invalid cell identifier".into());
        }
        let expires = NaiveDate::parse_from_str(&record[8..16], "%Y%m%d")
            .map_err(|_| "SSE 12: invalid cell permit expiry date")?;
        let mut extended = Zeroizing::new([0u8; 6]);
        extended[..5].copy_from_slice(hw_id);
        extended[5] = hw_id[0];
        let cipher: Blowfish =
            Blowfish::new_from_slice(extended.as_slice()).map_err(|_| INVALID_PERMIT)?;

        let read_block = |hex: &str| -> Result<Zeroizing<[u8; 8]>, String> {
            let mut block = Zeroizing::new([0u8; 8]);
            for (i, byte) in block.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)
                    .map_err(|_| "SSE 12: invalid hexadecimal permit field")?;
            }
            cipher.decrypt_block((&mut *block).into());
            Ok(block)
        };
        let checksum = read_block(&record[48..64])?;
        if checksum[..4] != crc32fast::hash(&record.as_bytes()[..48]).to_be_bytes()
            || checksum[4..] != [4; 4]
        {
            return Err(INVALID_PERMIT.into());
        }
        let mut keys = Zeroizing::new([[0u8; 5]; 2]);
        for (slot, hex) in keys.iter_mut().zip([&record[16..32], &record[32..48]]) {
            let plain = read_block(hex)?;
            if plain[5..] != [3; 3] {
                return Err(INVALID_PERMIT.into());
            }
            slot.copy_from_slice(&plain[..5]);
        }
        Ok((id.to_owned(), Self { expires, keys }))
    }

    /// The caller owns a zeroizing guard for the uncompressed transfer file.
    pub(super) fn unpack(
        &self,
        name: &str,
        ciphertext: &[u8],
        crc: u32,
    ) -> Result<Zeroizing<Vec<u8>>, String> {
        if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(8) {
            return Err("SSE 21: invalid encrypted ENC length".into());
        }
        for key in self.keys.iter() {
            let cipher: Blowfish = Blowfish::new_from_slice(key).map_err(|_| INVALID_PERMIT)?;
            // Try the current and next cell keys. Avoid decoding the entire chart
            // with a wrong key; the signed plaintext format is a single ZIP member.
            let mut first = Zeroizing::new([0u8; 8]);
            first.copy_from_slice(&ciphertext[..8]);
            cipher.decrypt_block((&mut *first).into());
            if !first.starts_with(b"PK\x03\x04") {
                continue;
            }
            let mut zip_bytes = Zeroizing::new(ciphertext.to_vec());
            for block in zip_bytes.as_chunks_mut::<8>().0 {
                cipher.decrypt_block(block.into());
            }
            let pad = *zip_bytes.last().unwrap() as usize;
            if !(1..=8).contains(&pad)
                || !zip_bytes[zip_bytes.len() - pad..]
                    .iter()
                    .all(|&n| n as usize == pad)
            {
                return Err("SSE 21: invalid encrypted ENC padding".into());
            }
            let clear_length = zip_bytes.len() - pad;
            let mut zip = zip::ZipArchive::new(Cursor::new(&zip_bytes[..clear_length]))
                .map_err(|_| "SSE 16: invalid compressed ENC")?;
            if zip.len() != 1 {
                return Err("SSE 16: expected one compressed ENC".into());
            }
            let member = zip
                .by_index(0)
                .map_err(|_| "SSE 16: unreadable compressed ENC")?;
            let filename = member.name().map_err(|_| "SSE 16: invalid ENC name")?;
            if filename != name || member.is_dir() || member.crc32() != crc {
                return Err("SSE 16: ENC name or declared checksum differs from catalogue".into());
            }
            let bytes = read_bounded(member, super::MAX_CLEAR, "SSE 16: invalid or oversized ENC")?;
            if crc32fast::hash(&bytes) != crc {
                return Err("SSE 16: decoded ENC checksum mismatch".into());
            }
            return Ok(bytes);
        }
        Err("SSE 21: no licensed cell key can open this chart".into())
    }
}

fn integer(lines: &mut std::str::Lines<'_>, label: &str) -> Result<BigUint, String> {
    if lines.next() != Some(label) {
        return Err(INVALID_SIGNATURE.into());
    }
    let value = lines
        .next()
        .and_then(|l| l.strip_suffix('.'))
        .ok_or(INVALID_SIGNATURE)?;
    if value.len() > 640 || !value.bytes().all(|c| c == b' ' || c.is_ascii_hexdigit()) {
        return Err(INVALID_SIGNATURE.into());
    }
    BigUint::parse_bytes(value.replace(' ', "").as_bytes(), 16)
        .ok_or_else(|| INVALID_SIGNATURE.into())
}

pub(super) fn public_key(bytes: &[u8]) -> Result<VerifyingKey, String> {
    let mut lines = std::str::from_utf8(bytes)
        .map_err(|_| INVALID_SIGNATURE)?
        .lines();
    let components = Components::from_components(
        integer(&mut lines, "// BIG p")?,
        integer(&mut lines, "// BIG q")?,
        integer(&mut lines, "// BIG g")?,
    )
    .map_err(|_| INVALID_SIGNATURE)?;
    let key = VerifyingKey::from_components(components, integer(&mut lines, "// BIG y")?)
        .map_err(|_| INVALID_SIGNATURE)?;
    if lines.next().is_some() {
        return Err(INVALID_SIGNATURE.into());
    }
    Ok(key)
}

fn signature(lines: &mut std::str::Lines<'_>) -> Result<Signature, String> {
    Signature::from_components(
        integer(lines, "// Signature part R:")?,
        integer(lines, "// Signature part S:")?,
    )
    .map_err(|_| INVALID_SIGNATURE.into())
}

pub(super) fn verify_cell(
    sa: &VerifyingKey,
    bytes: &[u8],
    ciphertext: &[u8],
) -> Result<(), String> {
    let text = std::str::from_utf8(bytes).map_err(|_| INVALID_SIGNATURE)?;
    let (sig, _) = text.split_once("// BIG p").ok_or(INVALID_SIGNATURE)?;
    let certificate = &bytes[sig.len()..]; // Keep signed CRLFs and final newline byte-for-byte.
    let mut sig_lines = sig.lines();
    let cell_signature = signature(&mut sig_lines)?;
    let certificate_signature = signature(&mut sig_lines)?;
    if sig_lines.next().is_some() {
        return Err(INVALID_SIGNATURE.into());
    }
    sa.verify_prehash(&Sha1::digest(certificate), &certificate_signature)
        .map_err(|_| "SSE 06: supplier certificate authentication failed")?;
    public_key(certificate)?
        .verify_prehash(&Sha1::digest(ciphertext), &cell_signature)
        .map_err(|_| "SSE 09: ENC cell signature authentication failed".into())
}

// Vec<(u32, Vec<u8>)> cannot derive Zeroize. This guard also covers errors
// halfway through an update chain, and unwinding from the native reader wrapper.
#[derive(Default)]
pub(super) struct TransferFiles(pub(super) Vec<(u32, Vec<u8>)>);
impl Drop for TransferFiles {
    fn drop(&mut self) {
        for (_, bytes) in &mut self.0 {
            bytes.zeroize();
        }
    }
}
