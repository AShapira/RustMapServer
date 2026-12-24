//! Original exchange members, read directly or expanded into bounded RAM from an original ZIP.
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use zip::ZipArchive;

const ARCHIVE_LIMIT: u64 = 16 << 30;
const DIRECTORY_LIMIT: u64 = 64 << 20;
const ENTRY_LIMIT: u64 = 131_072;
const EXPANDED_LIMIT: u64 = 32 << 30;
const CELL_LIMIT: u64 = 256 << 20;

type Archive = Arc<Mutex<ZipArchive<File>>>;
#[derive(Clone)]
pub(super) enum Member {
    File(PathBuf),
    Zip { archive: Archive, index: usize },
}
pub(super) type Groups = BTreeMap<String, BTreeMap<u32, Member>>;

#[derive(Clone)]
pub(super) struct Source {
    pub parts: Vec<(u32, Member)>,
    pub digest: [u8; 32],
}

fn bounded_read(reader: impl Read, size: u64, remaining: u64) -> Result<Vec<u8>, String> {
    if size > remaining {
        return Err("Cell input exceeds the 256 MiB exchange limit".into());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    reader
        .take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 != size {
        return Err("Exchange member size changed or is invalid".into());
    }
    Ok(bytes)
}

pub(super) type NumberedBuffers = Vec<(u32, Vec<u8>)>;

pub(super) fn read_parts(parts: &[(u32, Member)]) -> Result<(NumberedBuffers, [u8; 32]), String> {
    let mut digest = Sha256::new();
    let mut remaining = CELL_LIMIT;
    let mut buffers = Vec::with_capacity(parts.len());
    for (number, member) in parts {
        let bytes = match member {
            Member::File(path) => {
                let file =
                    File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
                let size = file.metadata().map_err(|e| e.to_string())?.len();
                bounded_read(file, size, remaining)?
            }
            Member::Zip { archive, index } => {
                let mut zip = archive.lock().map_err(|_| "Exchange ZIP lock failed")?;
                let file = zip
                    .by_index(*index)
                    .map_err(|e| format!("Cannot read chart in ZIP: {e}"))?;
                let size = file.size();
                bounded_read(file, size, remaining)?
            }
        };
        remaining -= bytes.len() as u64;
        digest.update(number.to_be_bytes());
        digest.update((bytes.len() as u64).to_be_bytes());
        digest.update(&bytes);
        buffers.push((*number, bytes));
    }
    Ok((buffers, digest.finalize().into()))
}

pub(super) fn cell_id(name: &str) -> bool {
    name.len() == 8 && name.bytes().all(|c| c.is_ascii_alphanumeric())
}

fn record(groups: &mut Groups, name: &str, regular: bool, member: Member) -> Result<(), String> {
    let name = name.to_ascii_uppercase();
    if matches!(name.as_str(), "PERMIT.TXT" | "ENC.PMT" | "IHO.CRT") {
        return Err("Protected exchanges require the S-63 input".into());
    }
    let Some((id, extension)) = name.rsplit_once('.') else {
        return Ok(());
    };
    if !cell_id(id) || extension.len() != 3 || !extension.bytes().all(|c| c.is_ascii_digit()) {
        return Ok(());
    }
    if !regular {
        return Err(format!("Unsupported chart input type for {name}"));
    }
    let number = extension.parse().unwrap();
    if groups
        .entry(id.into())
        .or_default()
        .insert(number, member)
        .is_some()
    {
        return Err(format!("Ambiguous duplicate input {name}"));
    }
    Ok(())
}

fn directory(path: &Path, groups: &mut Groups) -> Result<(), String> {
    for item in fs::read_dir(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))? {
        let item = item.map_err(|e| e.to_string())?;
        let kind = item.file_type().map_err(|e| e.to_string())?;
        if kind.is_dir() {
            directory(&item.path(), groups)?;
        } else {
            record(
                groups,
                &item.file_name().to_string_lossy(),
                kind.is_file(),
                Member::File(item.path()),
            )?;
        }
    }
    Ok(())
}

/// Select only catalog members, or the numbered siblings of one base file.
/// Do not let an unlisted file enter the update chain via a directory scan.
pub(super) fn configured(input: &crate::config::Input) -> Result<Groups, String> {
    let mut groups = Groups::new();
    if let Some(dir) = &input.directory {
        directory(dir, &mut groups)?;
    } else if let Some(base) = &input.cell {
        let id = base
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| cell_id(s))
            .ok_or("Expected an eight-character cell ID")?;
        if !base.is_file() || base.extension().is_none_or(|x| x != "000") {
            return Err("Expected a .000 base cell".into());
        }
        for item in fs::read_dir(base.parent().ok_or("Missing cell directory")?)
            .map_err(|e| e.to_string())?
        {
            let item = item.map_err(|e| e.to_string())?;
            let name = item.file_name();
            let name = name.to_string_lossy();
            if name
                .split_once('.')
                .is_some_and(|(s, _)| s.eq_ignore_ascii_case(id))
            {
                record(
                    &mut groups,
                    &name,
                    item.file_type().map_err(|e| e.to_string())?.is_file(),
                    Member::File(item.path()),
                )?;
            }
        }
    } else if let Some(cat) = &input.catalog {
        if cat
            .file_name()
            .is_none_or(|n| !n.eq_ignore_ascii_case("CATALOG.031"))
            || !cat.is_file()
        {
            return Err("Expected CATALOG.031".into());
        }
        let root = cat.parent().ok_or("Missing catalog directory")?;
        let file = File::open(cat).map_err(|e| e.to_string())?;
        let bytes = bounded_read(
            &file,
            file.metadata().map_err(|e| e.to_string())?.len(),
            DIRECTORY_LIMIT,
        )?;
        let mut stream = bytes.as_slice();
        while !stream.is_empty() {
            let Some(field) = crate::protected::exchange::record(&mut stream, b"CATD")? else {
                continue;
            };
            let mut fields = field.get(12..).ok_or("Invalid CATD")?.split(|b| *b == 31);
            let file = fields.next().ok_or("Missing CATD filename")?;
            if !fields.nth(2).is_some_and(|s| s.starts_with(b"BIN")) {
                continue;
            }
            let relative = std::str::from_utf8(file)
                .map_err(|_| "Invalid catalog filename")?
                .replace('\\', "/");
            if relative.contains(':')
                || relative.is_empty()
                || !Path::new(&relative)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                return Err(format!("Unsafe catalog path {relative}"));
            }
            let name = relative.rsplit('/').next().unwrap();
            if !name.rsplit_once('.').is_some_and(|(id, n)| {
                cell_id(id) && n.len() == 3 && n.bytes().all(|b| b.is_ascii_digit())
            }) {
                continue;
            }
            let path = root.join(&relative);
            let real = path
                .canonicalize()
                .map_err(|e| format!("{relative}: {e}"))?;
            if !real.starts_with(root) || real != path || !real.is_file() {
                return Err(format!("Invalid catalog member {relative}"));
            }
            record(&mut groups, name, true, Member::File(real))?;
        }
    }
    Ok(groups)
}

fn u16le(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(data[offset..offset + 2].try_into().unwrap())
}
fn u32le(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}
fn u64le(data: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(data[offset..offset + 8].try_into().unwrap())
}

/// Read the classic or ZIP64 end record before the ZIP library allocates its
/// central-directory index. Its indexed view coalesces duplicate member names,
/// so the declared count must also equal the number of addressable entries.
fn entry_count(file: &mut (impl Read + Seek), length: u64) -> Result<usize, String> {
    if length > ARCHIVE_LIMIT {
        return Err("Exchange ZIP exceeds 16 GiB".into());
    }
    let tail_len = length.min(22 + 65_535 + 20) as usize;
    file.seek(SeekFrom::End(-(tail_len as i64)))
        .map_err(|e| e.to_string())?;
    let mut tail = vec![0; tail_len];
    file.read_exact(&mut tail).map_err(|e| e.to_string())?;
    let i = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| {
            tail[i..].starts_with(b"PK\x05\x06")
                && i + 22 + usize::from(u16le(&tail, i + 20)) == tail.len()
        })
        .ok_or("Missing ZIP directory terminator")?;
    let (disk, cd_disk, count_disk, count) = (
        u16le(&tail, i + 4),
        u16le(&tail, i + 6),
        u16le(&tail, i + 8),
        u16le(&tail, i + 10),
    );
    let (count, dir_size) = if i >= 20 && tail[i - 20..].starts_with(b"PK\x06\x07") {
        let loc = i - 20;
        if u32le(&tail, loc + 4) != 0 || u32le(&tail, loc + 16) != 1 {
            return Err("Multi-volume ZIP64 is unsupported".into());
        }
        let mut hdr = [0; 56];
        file.seek(SeekFrom::Start(u64le(&tail, loc + 8)))
            .and_then(|_| file.read_exact(&mut hdr))
            .map_err(|_| "Invalid ZIP64 directory")?;
        if !hdr.starts_with(b"PK\x06\x06")
            || u32le(&hdr, 16) != 0
            || u32le(&hdr, 20) != 0
            || u64le(&hdr, 24) != u64le(&hdr, 32)
        {
            return Err("Invalid ZIP64 directory".into());
        }
        (u64le(&hdr, 32), u64le(&hdr, 40))
    } else {
        if disk != 0 || cd_disk != 0 || count != count_disk {
            return Err("Multi-volume exchange ZIP is unsupported".into());
        }
        (u64::from(count), u64::from(u32le(&tail, i + 12)))
    };
    if count > ENTRY_LIMIT || dir_size > DIRECTORY_LIMIT {
        return Err("Exchange ZIP directory exceeds input limits".into());
    }
    Ok(count as usize)
}

pub(super) fn collect(root: &Path) -> Result<Groups, String> {
    let mut groups = Groups::new();
    if root.is_dir() {
        // An operator can switch a symlink to a new immutable delivery during reload.
        let original = root
            .canonicalize()
            .map_err(|e| format!("Cannot resolve chart directory: {e}"))?;
        directory(&original, &mut groups)?;
        return Ok(groups);
    }
    if !root
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        return Err("Chart input must be an exchange directory or original ZIP".into());
    }
    if !root.is_file() {
        return Err("Exchange ZIP is not a regular file".into());
    }
    let mut file = File::open(root).map_err(|e| format!("Cannot open {}: {e}", root.display()))?;
    let length = file.metadata().map_err(|e| e.to_string())?.len();
    let count = entry_count(&mut file, length)?;
    let archive = Arc::new(Mutex::new(
        ZipArchive::new(file).map_err(|e| format!("Invalid chart ZIP: {e}"))?,
    ));
    let mut zip = archive.lock().map_err(|_| "Exchange ZIP lock failed")?;
    scan_zip(&mut *zip, count, |name, regular, index| {
        record(
            &mut groups,
            name,
            regular,
            Member::Zip {
                archive: Arc::clone(&archive),
                index,
            },
        )
    })?;
    Ok(groups)
}

fn scan_zip<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    count: usize,
    mut member_at: impl FnMut(&str, bool, usize) -> Result<(), String>,
) -> Result<(), String> {
    if zip.len() != count {
        return Err("Duplicate member or inconsistent ZIP directory".into());
    }
    let mut expanded = 0u64;
    for index in 0..zip.len() {
        let member = zip.by_index_raw(index).map_err(|e| e.to_string())?;
        let path = member
            .enclosed_name()
            .ok_or("Unsafe exchange ZIP member name")?;
        expanded = expanded
            .checked_add(member.size())
            .filter(|s| *s <= EXPANDED_LIMIT)
            .ok_or("Expanded ZIP exceeds 32 GiB")?;
        if member.is_dir() {
            continue;
        }
        let name = path
            .file_name()
            .ok_or("Invalid exchange ZIP member name")?
            .to_string_lossy();
        member_at(&name, member.is_file(), index)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    fn sample(names: &[&str]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for name in names {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"exchange data").unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn inventory(data: Vec<u8>) -> Result<Groups, String> {
        let length = data.len() as u64;
        let mut input = Cursor::new(data);
        let count = entry_count(&mut input, length)?;
        let mut archive = ZipArchive::new(input).map_err(|e| e.to_string())?;
        let mut groups = Groups::new();
        scan_zip(&mut archive, count, |name, regular, _| {
            record(&mut groups, name, regular, Member::File(name.into()))
        })?;
        Ok(groups)
    }

    #[test]
    fn zip_uses_named_members_and_rejects_conflicting_and_protected_inputs() {
        let ok = inventory(sample(&[
            "ENC_ROOT/US5NY1AI.000",
            "updates/US5NY1AI.001",
            "CATALOG.031",
        ]))
        .unwrap();
        assert_eq!(
            ok["US5NY1AI"].keys().copied().collect::<Vec<_>>(),
            vec![0, 1]
        );
        assert!(inventory(sample(&["a/US5NY1AI.000", "b/US5NY1AI.000"])).is_err());
        assert!(inventory(sample(&["a/US5NY1AI.000", "license/PERMIT.TXT"])).is_err());
        assert!(inventory(sample(&["../US5NY1AI.000"])).is_err());
        let mut duplicate = sample(&["US5NY1AI.000", "US5NY1BI.000"]);
        for i in 0..duplicate.len() - 8 {
            if duplicate[i..].starts_with(b"US5NY1BI") {
                duplicate[i + 6] = b'A';
            }
        }
        assert!(inventory(duplicate).is_err());
    }

    #[test]
    fn zip_limits_precede_expansion() {
        assert!(entry_count(&mut Cursor::new([]), ARCHIVE_LIMIT + 1).is_err());
        let mut oversized = sample(&["US5NY1AI.000"]);
        let end = oversized.len() - 22;
        oversized[end + 12..end + 16].copy_from_slice(&(DIRECTORY_LIMIT as u32 + 1).to_le_bytes());
        assert!(inventory(oversized).is_err());
        assert!(bounded_read(Cursor::new(b"abc"), 3, 2).is_err());
        assert!(bounded_read(Cursor::new(b"abcd"), 3, 3).is_err());
        assert!(bounded_read(Cursor::new(b"ab"), 3, 3).is_err());
    }
}
