//! Read-only S-63 data client for the IHO Appendix 1 reference exchanges.
//!
//! This profile authorizes only published reference transfers supplied for software
//! testing. Its installation identity is the public Appendix 1 identity.
//! Operational OEM identities and customer exchange sets require a separate
//! provisioning and licensing integration.

mod crypto;
pub(crate) mod exchange;

use chrono::{NaiveDate, Utc};
use crypto::{Permit, TransferFiles};
use exchange::Delivery;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;
use zeroize::Zeroizing;
use zip::ZipArchive;

use crate::chart::{decode_exchange, Cell};

const MAX_CLEAR: usize = 4 << 20;
const TEST_HW_ID: &[u8; 5] = b"12345"; // Published Appendix 1 test identity.
#[cfg(test)]
const ROOT: &str = "S-63 Test 5.1/Encrypted/ENC_ROOT";
const TRUST_PATH: &str = "S-63 Test 3.1/IHO SA Public Key.txt";
const PERMITS_PATH: &str = "S-63 Test 2.1/Extended Permit Files/permit.txt";

const TEST_WARNING: &str = "IHO S-63 TEST DATA - NOT FOR NAVIGATION";

// IHO Appendix 1 v1.5, encrypted test sets 5.1, 5.3 and 7.2. Keep the
// *test licence* separate from format parsing and signature authentication.
// Some published historic test material includes its supplier's signing key.
const TEST_TRANSFERS: &[&str] = &[
    "f8d9aaeafedc13f4ff64999289f2e2f9c45ea0dd28366e0620761c0631c17d35",
    "b0f1716ea19b21e0d7f40a5e5b7db6e28466d78bc07c0ad772b0850a4d24c55e",
    "80886c686e98b3b66fb77a5cb30b326c48877151f39bf866da6ee2f10fb6b278",
    "234b2e1ef51bf08545758d51fad77a32bac338ee4de410d91b02bd34077dd13d",
    "54d636748330028cf598b7a7c0b7210df943c78cbcebed9d680ec396df9e5a1b",
    "56bfad5b91db862c8ffdf1e1bbc5315584f6f6c5423ab8cf039278df7fb00b74",
    "d97c067983c9c914a7b3ccfdfa774d0b55bcf5137fa8cf9ba47b454aee06c7b0",
    "aa2533a56c5780d9e6effccfab64b78773671b14fa4f989b0b7a6f83f1d42829",
];

/// Only encrypted transfer files, their permits, and public product metadata
/// survive import. Decoding and rendering do not need the source ZIP to stay open.
pub struct IhoTestExchange {
    charts: BTreeMap<String, TestChart>,
}
struct TestChart {
    permit: Permit,
    product: Product,
    files: Vec<(Delivery, Vec<u8>)>,
}
struct Product {
    edition: u32,
    update: u32,
    bounds: [f64; 4],
}

impl IhoTestExchange {
    pub fn open(path: &Path) -> Result<Self, String> {
        if path.is_dir() {
            return Self::open_directory(path);
        }
        let file = File::open(path).map_err(|_| "could not open IHO S-63 test ZIP")?;
        if file
            .metadata()
            .map_err(|_| "could not stat IHO S-63 test ZIP")?
            .len()
            > 16 << 20
        {
            return Err("IHO S-63 test ZIP exceeds its size limit".into());
        }
        Self::read_archive(file)
    }

    // Limit anonymous access to the exact test-only subset built by tools/sample.py.
    // Verify and parse the very same bytes, even when the installation is writable.
    pub fn mounted_sample() -> Result<Self, String> {
        let path = std::env::var_os("RUSTMAP_TEST_ASSET")
            .unwrap_or_else(|| "/opt/rustmapserver/samples/s63/5.1.zip".into());
        let mut data = Vec::new();
        File::open(path)
            .and_then(|f| f.take(16 << 20).read_to_end(&mut data))
            .map_err(|e| format!("Cannot load S-63 test asset: {e}"))?;
        pinned(
            &data,
            "14329b5a82525c9cc17d42160a7be40278ac933bbf20ae0498961a1d7b381a56",
            "Unexpected IHO test asset",
        )?;
        Self::read_archive(std::io::Cursor::new(data))
    }

    fn read_archive(file: impl Read + Seek) -> Result<Self, String> {
        let mut archive = ZipArchive::new(file).map_err(|_| "invalid IHO S-63 test ZIP")?;
        let trust = member(&mut archive, TRUST_PATH, 4096)?;
        let permits = member(&mut archive, PERMITS_PATH, 64 << 10)?;
        Self::from_exchange(&trust, &permits, |path, limit| {
            member(
                &mut archive,
                &format!("S-63 Test 5.1/Encrypted/{path}"),
                limit,
            )
        })
    }

    /// Accept the actual extracted IHO directory layout or a self-contained
    /// exchange root with read-only IHO.PUB and PERMIT.TXT alongside ENC_ROOT.
    pub fn open_directory(root: &Path) -> Result<Self, String> {
        let root = root
            .canonicalize()
            .map_err(|_| "could not open test exchange directory")?;
        let (trust, permits) = if root.join("PERMIT.TXT").is_file()
            || root.join("IHO.PUB").is_file()
        {
            (
                directory_member(&root, "IHO.PUB", 4096)?,
                directory_member(&root, "PERMIT.TXT", 64 << 10)?,
            )
        } else {
            let test = root.parent().ok_or("missing IHO test suite root")?;
            let suite = test.parent().ok_or("missing IHO test suite root")?;
            let permit = match test.file_name().and_then(|v| v.to_str()) {
                Some("S-63 Test 5.1" | "S-63 Test 5.3") => PERMITS_PATH,
                Some("S-63 Test 7.2") => {
                    "S-63 Test 7.2/Cell Permit files/Extended Permit Files/permit.txt"
                }
                _ => return Err("supply IHO.PUB and PERMIT.TXT at the test exchange root".into()),
            };
            (
                directory_member(suite, TRUST_PATH, 4096)?,
                directory_member(suite, permit, 64 << 10)?,
            )
        };
        Self::from_exchange(&trust, &permits, |path, limit| {
            directory_member(&root, path, limit)
        })
    }

    fn from_exchange(
        trust: &[u8],
        permits: &[u8],
        mut read: impl FnMut(&str, usize) -> Result<Vec<u8>, String>,
    ) -> Result<Self, String> {
        pinned(
            trust,
            "4bf2ac1a5b61e8a899be38fe5a6fd805fca5cf47322cb0bd243ae0c3daf2d7d1",
            "SSE 05: wrong IHO test trust anchor",
        )?;
        let authority = crypto::public_key(trust)?;
        let serial = read("ENC_ROOT/SERIAL.ENC", 4096)?;
        let supplier = std::str::from_utf8(serial.get(..2).ok_or("missing supplier identity")?)
            .map_err(|_| "invalid supplier identity")?;
        let products = read("INFO/PRODUCTS.TXT", 64 << 10)?;
        let mut products = product_list(&products)?;
        let mut permitted = BTreeMap::new();
        for line in enc_section(permits)? {
            let fields: Vec<_> = line.split(',').collect();
            if fields.len() < 4 || fields[1] != "0" {
                return Err("SSE 12: invalid subscription permit".into());
            }
            if fields[3] != supplier {
                continue;
            }
            let (id, permit) = Permit::parse(fields[0], TEST_HW_ID)?;
            if permitted.insert(id, permit).is_some() {
                return Err("duplicate test cell permit".into());
            }
        }
        let mut files: BTreeMap<String, Vec<(Delivery, Vec<u8>)>> = BTreeMap::new();
        let mut accepted = BTreeSet::new();
        for d in exchange::catalogue(&read("ENC_ROOT/CATALOG.031", 64 << 10)?)? {
            let id = &d.name[..8];
            let Some(permit) = permitted.get(id) else {
                continue;
            };
            check_issue_date(permit.expires, d.issued)?;
            let encrypted = read(&format!("ENC_ROOT/{}", d.path), MAX_CLEAR)?;
            let signature = read(&format!("ENC_ROOT/{}", d.signature), 4096)?;
            crypto::verify_cell(&authority, &signature, &encrypted)?;
            let hex = format!("{:x}", Sha256::digest(&encrypted));
            if !TEST_TRANSFERS.contains(&hex.as_str()) {
                return Err("chart is outside the IHO software-test grant".into());
            }
            if !accepted.insert(hex) {
                return Err("duplicate protected transfer in catalogue".into());
            }
            files.entry(id.to_owned()).or_default().push((d, encrypted));
        }
        if files.is_empty() {
            return Err("SSE 11: no matching cell permits".into());
        }
        let mut charts = BTreeMap::new();
        for (id, mut files) in files {
            exchange::validate_sequence(&mut files)?;
            let product = products
                .remove(&id)
                .ok_or("cell absent from supplier's complete product listing")?;
            if product.edition == 0 {
                return Err("cancelled ENC in supplier product listing".into());
            }
            let permit = permitted.remove(&id).ok_or("SSE 11: no cell permit")?;
            charts.insert(
                id,
                TestChart {
                    permit,
                    product,
                    files,
                },
            );
        }
        let exchange = Self { charts };
        // Validate every chain before a reload can publish this generation.
        for id in exchange.ids() {
            exchange.decode(id)?;
        }
        Ok(exchange)
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.charts.keys().map(String::as_str)
    }

    pub fn bounds(&self, id: &str) -> Option<[f64; 4]> {
        self.charts.get(id).map(|chart| chart.product.bounds)
    }

    pub fn warnings(&self, id: &str) -> Vec<String> {
        let Some(chart) = self.charts.get(id) else {
            return vec![];
        };
        let mut result = vec![TEST_WARNING.to_owned()];
        if Utc::now().date_naive() > chart.permit.expires {
            result.push(format!("SSE 25: The permit for ENC {id} has expired. This cell may be out of date and MUST NOT be used for Primary NAVIGATION."));
        }
        if let Some((latest, _)) = chart.files.iter().max_by_key(|(d, _)| d.update) {
            if (latest.edition, latest.update) < (chart.product.edition, chart.product.update) {
                result.push(format!("SSE 27: ENC {id} is not up to date. A New Edition, Re-issue or Update for this cell is missing and therefore MUST NOT be used for Primary NAVIGATION."));
            }
        }
        result
    }

    pub fn decode(&self, id: &str) -> Result<Cell, String> {
        self.decode_for_render(id, false)
    }

    pub fn decode_for_render(&self, id: &str, update_review: bool) -> Result<Cell, String> {
        let chart = self
            .charts
            .get(id)
            .ok_or("SSE 11: no test permit for cell")?;
        let mut files = TransferFiles::default();
        for (delivery, encrypted) in &chart.files {
            let mut clear = chart
                .permit
                .unpack(&delivery.name, encrypted, delivery.crc32)?;
            exchange::verify_header(&clear, delivery)?;
            files.0.push((delivery.number, std::mem::take(&mut *clear)));
        }
        let mut cell = decode_exchange(id, &mut files.0)?;
        if update_review {
            cell.prepare_review(&mut files.0)?;
        }
        drop(files);
        let (latest, _) = chart
            .files
            .iter()
            .max_by_key(|(d, _)| d.update)
            .ok_or("missing base ENC")?;
        if (cell.meta.edition, cell.meta.update) != (latest.edition, latest.update) {
            return Err("SSE 23: installed ENC differs from the authenticated exchange".into());
        }
        Ok(cell)
    }
}

fn check_issue_date(expires: NaiveDate, issued: NaiveDate) -> Result<(), String> {
    if issued > expires {
        return Err("SSE 15: ENC was issued after the cell permit expired".into());
    }
    Ok(())
}

fn directory_member(root: &Path, path: &str, limit: usize) -> Result<Vec<u8>, String> {
    let target = root
        .join(path)
        .canonicalize()
        .map_err(|_| format!("missing IHO test member {path}"))?;
    if !target.starts_with(root) {
        return Err("test exchange path escapes its root".into());
    }
    let f = File::open(target).map_err(|_| "unreadable test exchange member")?;
    let meta = f
        .metadata()
        .map_err(|_| "unreadable test exchange member")?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err("invalid or oversized test exchange member".into());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    f.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "unreadable test exchange member")?;
    if bytes.len() > limit {
        return Err("oversized test exchange member".into());
    }
    Ok(bytes)
}

fn pinned(data: &[u8], hex: &str, message: &str) -> Result<(), String> {
    if format!("{:x}", Sha256::digest(data)) != hex {
        return Err(message.to_owned());
    }
    Ok(())
}

fn member<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    path: &str,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let file = archive
        .by_name(path)
        .map_err(|_| format!("missing IHO test member {path}"))?;
    read_bounded(file, limit, "invalid or oversized IHO test member")
        .map(|mut bytes| std::mem::take(&mut *bytes))
}

fn read_bounded<R: Read>(
    member: zip::read::ZipFile<'_, R>,
    limit: usize,
    error: &str,
) -> Result<Zeroizing<Vec<u8>>, String> {
    let size = usize::try_from(member.size()).map_err(|_| error)?;
    if size > limit {
        return Err(error.to_owned());
    }
    // A fixed allocation prevents unbounded DEFLATE output and never moves a
    // partially decompressed transfer through non-zeroized Vec reallocations.
    let mut bytes = Zeroizing::new(vec![0; size]);
    let mut member = member;
    member.read_exact(&mut bytes).map_err(|_| error)?;
    if member.read(&mut [0u8; 1]).map_err(|_| error)? != 0 {
        return Err(error.to_owned());
    }
    Ok(bytes)
}

fn enc_section(bytes: &[u8]) -> Result<impl Iterator<Item = &str>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "invalid ENC records")?;
    let mut lines = text.lines();
    if !lines.any(|line| line == ":ENC") {
        return Err("missing ENC record section".into());
    }
    Ok(lines
        .take_while(|l| !l.starts_with(':'))
        .filter(|l| !l.is_empty()))
}

fn product_list(bytes: &[u8]) -> Result<BTreeMap<String, Product>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "invalid product record")?;
    if !text.lines().any(|l| l == ":CONTENT FULL") {
        return Err("a full supplier product listing is required".into());
    }
    let mut result = BTreeMap::new();
    for record in enc_section(bytes)? {
        let f: Vec<_> = record.split(',').collect();
        if f.len() < 10 {
            return Err("incomplete product record".into());
        }
        let id = f[0]
            .strip_suffix(".000")
            .ok_or("invalid product name")?
            .to_owned();
        let coord = |n: usize| f[n].parse::<f64>().map_err(|_| "invalid product extent");
        let bounds = [coord(7)?, coord(6)?, coord(9)?, coord(8)?];
        if !bounds.iter().all(|n| n.is_finite())
            || bounds[0].abs() > 180.
            || bounds[2].abs() > 180.
            || bounds[1].abs() > 90.
            || bounds[3].abs() > 90.
            || bounds[1] > bounds[3]
        {
            return Err("invalid product extent".into());
        }
        let product = Product {
            bounds,
            edition: f[2].parse().map_err(|_| "invalid product edition")?,
            update: if f[4].is_empty() {
                0
            } else {
                f[4].parse().map_err(|_| "invalid product update")?
            },
        };
        if result.insert(id, product).is_some() {
            return Err("duplicate product record".into());
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
