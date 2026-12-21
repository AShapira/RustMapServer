//! ISO 8211 directory and exchange-catalogue fields used by S-63 authentication.
use chrono::NaiveDate;
use std::path::{Component, Path};

pub(super) struct Delivery {
    pub path: String,
    pub name: String,
    pub signature: String,
    pub edition: u32,
    // A reissued .000 can contain previously issued updates.
    pub update: u32,
    pub number: u32,
    pub issued: NaiveDate,
    pub crc32: u32,
}
const BAD_RECORD: &str = "invalid ISO 8211 record";

fn decimal(bytes: &[u8]) -> Result<usize, String> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(BAD_RECORD.into());
    }
    std::str::from_utf8(bytes)
        .unwrap()
        .parse()
        .map_err(|_| BAD_RECORD.into())
}

pub(crate) fn record<'a>(stream: &mut &'a [u8], tag: &[u8; 4]) -> Result<Option<&'a [u8]>, String> {
    let leader = stream.get(..24).ok_or(BAD_RECORD)?;
    let length = decimal(&leader[..5])?;
    let start = decimal(&leader[12..17])?;
    if start < 25 || start > length || length > stream.len() {
        return Err(BAD_RECORD.into());
    }
    let (bytes, rest) = stream.split_at(length);
    *stream = rest;
    if leader[6] == b'L' {
        return Ok(None);
    }
    let lengths = decimal(&leader[20..21])?;
    let positions = decimal(&leader[21..22])?;
    let tags = decimal(&leader[23..24])?;
    let width = tags + lengths + positions;
    if tags != 4
        || positions == 0
        || lengths == 0
        || bytes[start - 1] != 0x1e
        || (start - 25) % width != 0
    {
        return Err(BAD_RECORD.into());
    }
    for e in bytes[24..start - 1].chunks_exact(width) {
        if &e[..tags] == tag {
            let size = decimal(&e[tags..tags + lengths])?;
            let offset = decimal(&e[tags + lengths..])?;
            let begin = start.checked_add(offset).ok_or(BAD_RECORD)?;
            let end = begin.checked_add(size).ok_or(BAD_RECORD)?;
            return Ok(Some(
                bytes
                    .get(begin..end)
                    .and_then(|field| field.strip_suffix(&[0x1e]))
                    .ok_or(BAD_RECORD)?,
            ));
        }
    }
    Ok(None)
}

pub(super) fn catalogue(mut input: &[u8]) -> Result<Vec<Delivery>, String> {
    let mut deliveries = Vec::new();
    while !input.is_empty() {
        let Some(field) = record(&mut input, b"CATD")? else {
            continue;
        };
        let text =
            std::str::from_utf8(field.get(12..).ok_or(BAD_RECORD)?).map_err(|_| BAD_RECORD)?;
        let fields: Vec<_> = text.split('\x1f').collect();
        if fields.len() < 9 || !fields[3].starts_with("BIN") {
            continue;
        }
        let path = fields[0].replace('\\', "/");
        if path.contains(':')
            || !Path::new(&path)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
        {
            return Err("invalid ENC exchange path".into());
        }
        let offset = path.rfind('/').map_or(0, |n| n + 1);
        let name = &path[offset..];
        let Some((id, suffix)) = name.rsplit_once('.') else {
            continue;
        };
        if id.len() != 8 || suffix.len() != 3 || !suffix.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if !id
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            || !(b'1'..=b'6').contains(&id.as_bytes()[2])
        {
            return Err("invalid ENC catalogue cell identifier".into());
        }
        let number = suffix.parse::<u32>().map_err(|_| BAD_RECORD)?;
        let attr = |key: &str| {
            fields[8]
                .trim_end_matches(';')
                .split(',')
                .filter_map(|v| v.split_once('='))
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v)
                .ok_or("missing S-63 catalogue metadata")
        };
        let edition = attr("EDTN")?.parse().map_err(|_| BAD_RECORD)?;
        let update = attr("UPDN")?.parse().map_err(|_| BAD_RECORD)?;
        if edition == 0 {
            return Err("cancelled ENC in active test exchange".into());
        }
        if number != 0 && update != number {
            return Err("SSE 23: update filename and catalogue disagree".into());
        }
        let issued = NaiveDate::parse_from_str(attr("ISDT")?, "%Y%m%d")
            .map_err(|_| "invalid catalogue issue date")?;
        let crc32 = u32::from_str_radix(fields[7], 16).map_err(|_| "invalid catalogue CRC")?;
        let sig_char = b'I' + id.as_bytes()[2] - b'1';
        let mut signature = path.as_bytes().to_vec();
        signature[offset + 2] = sig_char;
        deliveries.push(Delivery {
            name: name.to_owned(),
            path,
            signature: String::from_utf8(signature).unwrap(),
            number,
            edition,
            update,
            issued,
            crc32,
        });
    }
    if deliveries.is_empty() {
        return Err("no protected ENC cells in CATALOG.031".into());
    }
    Ok(deliveries)
}

// The protected transfer signs the cell itself, not the external exchange catalogue.
// Bind the import/expiry decision to the actual issue date inside the signed cell.
pub(super) fn verify_header(mut input: &[u8], delivery: &Delivery) -> Result<(), String> {
    while !input.is_empty() {
        let Some(dsid) = record(&mut input, b"DSID")? else {
            continue;
        };
        let mut parts = dsid.get(7..).ok_or(BAD_RECORD)?.splitn(4, |&b| b == 0x1f);
        let name = parts.next().ok_or(BAD_RECORD)?;
        let edition = decimal(parts.next().ok_or(BAD_RECORD)?)?;
        let update = decimal(parts.next().ok_or(BAD_RECORD)?)?;
        let raw = parts.next().and_then(|v| v.get(8..16)).ok_or(BAD_RECORD)?;
        let date = std::str::from_utf8(raw)
            .ok()
            .and_then(|t| NaiveDate::parse_from_str(t, "%Y%m%d").ok());
        if name != delivery.name.as_bytes()
            || edition != delivery.edition as usize
            || update != delivery.update as usize
            || date != Some(delivery.issued)
        {
            return Err("SSE 23: signed cell metadata differs from the exchange catalogue".into());
        }
        return Ok(());
    }
    Err("missing signed ENC identity record".into())
}

pub(super) fn validate_sequence(files: &mut [(Delivery, Vec<u8>)]) -> Result<(), String> {
    files.sort_by_key(|(d, _)| d.number);
    let first = &files.first().ok_or("missing cell base")?.0;
    if first.number != 0 {
        return Err("SSE 23: missing cell base".into());
    }
    let mut applied = first.update;
    let mut preceding = 0;
    for (next, _) in &files[1..] {
        if next.number == preceding
            || next.edition != first.edition
            || (next.number > applied && next.number != applied + 1)
        {
            return Err("SSE 23: invalid update chain".into());
        }
        preceding = next.number;
        applied = applied.max(next.number);
    }
    Ok(())
}
