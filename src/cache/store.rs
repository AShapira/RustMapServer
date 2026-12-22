//! Single writer, bounded synchronous admission. Slow readers never pin
//! decoded cells for a background queue. All callers run on blocking workers.
use super::*;
#[cfg(target_os = "linux")]
use std::os::{
    fd::AsRawFd,
    unix::fs::{MetadataExt, OpenOptionsExt},
};
use std::{
    collections::{BTreeSet, HashMap},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    sync::Mutex,
    time::{Duration, Instant},
};

const MAGIC: &[u8; 8] = b"ENC-S57\x01";
const HEADER: u64 = 48;
const MARKER: &str = ".rustmap-s57-v1";
const TEMP: &str = ".enc-part";
const MAX: u64 = 128 << 20;
#[derive(Default)]
struct State {
    entries: HashMap<String, (u64, u64)>, // allocated bytes, last access sequence
    lru: BTreeSet<(bool, u64, String)>,
    bytes: u64,
    seq: u64,
    retry: Option<Instant>,
}
impl State {
    fn touch(&mut self, n: &str, size: u64) {
        self.seq += 1;
        let metadata = n.starts_with("i-");
        if let Some((previous, age)) = self.entries.insert(n.to_owned(), (size, self.seq)) {
            self.lru.remove(&(metadata, age, n.to_owned()));
            self.bytes -= previous;
        }
        self.lru.insert((metadata, self.seq, n.to_owned()));
        self.bytes += size;
    }
}

pub struct Store {
    root: PathBuf,
    dir: File,
    limit: u64,
    floor: u64,
    state: Mutex<State>,
}

fn name(part: Part, k: &Key) -> String {
    use std::fmt::Write;
    let mut n = String::from(match part {
        Part::Index => "i-",
        Part::Cells => "c-",
        Part::Tiles => "t-",
    });
    for x in k {
        write!(n, "{x:02x}").unwrap();
    }
    n
}
fn owned(n: &str) -> bool {
    matches!(n.as_bytes(), [b'i' | b'c' | b't', b'-', ..])
        && n.len() == 66
        && n.as_bytes()[2..].iter().all(u8::is_ascii_hexdigit)
}
#[cfg(target_os = "linux")]
fn allocated(m: &fs::Metadata) -> u64 {
    m.blocks() * 512
}
#[cfg(not(target_os = "linux"))]
fn allocated(m: &fs::Metadata) -> u64 {
    m.len()
}

impl Store {
    // Anchor accesses to the locked directory even if the mount path is replaced.
    fn directory(&self) -> PathBuf {
        #[cfg(target_os = "linux")]
        {
            PathBuf::from(format!("/proc/self/fd/{}", self.dir.as_raw_fd()))
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.root.clone()
        }
    }
    pub fn check_paths(&self, inputs: &[&Path]) -> Result<(), String> {
        for input in inputs {
            let p = input
                .canonicalize()
                .map_err(|e| format!("Cannot verify input location: {e}"))?;
            if p.starts_with(&self.root) || self.root.starts_with(&p) {
                return Err("Cache directory overlaps an input".into());
            }
        }
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    pub fn open(_: &Path, _: &[&Path], _: u64, _: u64) -> Result<Option<Self>, String> {
        Err("Disk caching requires Linux".into())
    }

    #[cfg(target_os = "linux")]
    pub fn open(
        root: &Path,
        inputs: &[&Path],
        limit: u64,
        floor: u64,
    ) -> Result<Option<Self>, String> {
        let path = root
            .canonicalize()
            .map_err(|e| format!("Supply an existing private cache directory: {e}"))?;
        if std::path::absolute(root).map_err(|e| e.to_string())? != path {
            return Err("Use the direct cache path without symlinks or ..".into());
        }
        let dir = File::open(&path).map_err(|e| e.to_string())?;
        let meta = dir.metadata().map_err(|e| e.to_string())?;
        // SAFETY: geteuid has no preconditions.
        if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
            return Err("Use a private cache directory owned by the server (0700)".into());
        }
        let s = Self {
            root: path,
            dir,
            limit,
            floor,
            state: Mutex::default(),
        };
        s.check_paths(inputs)?;
        if let Err(e) = s.dir.try_lock() {
            tracing::warn!("Disk cache unavailable ({e}), using RAM");
            return Ok(None);
        }
        if let Err(e) = s.scan() {
            tracing::warn!("Cache scan failed ({e}), using RAM");
            return Ok(None);
        }
        Ok(Some(s))
    }
    #[cfg(target_os = "linux")]
    fn scan(&self) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();
        let mut interrupted = false;
        let root = self.directory();
        let marker = root.join(MARKER);
        if !marker.try_exists()? {
            if fs::read_dir(&root)?.next().is_some() {
                return Err(io::Error::other(
                    "refusing unmarked nonempty cache directory",
                ));
            }
            if self.free()?.0 < self.floor {
                return Err(io::Error::other("free-space reserve reached"));
            }
            File::create_new(marker)?;
        }
        for f in fs::read_dir(&root)? {
            let f = f?;
            let n = f
                .file_name()
                .into_string()
                .map_err(|_| io::Error::other("unexpected name"))?;
            let m = fs::symlink_metadata(f.path())?;
            if !m.is_file() || m.nlink() != 1 || (!owned(&n) && n != TEMP && n != MARKER) {
                return Err(io::Error::other(
                    "unexpected entry in dedicated cache directory",
                ));
            }
            if n == MARKER {
                continue;
            }
            if n == TEMP {
                interrupted = true;
                continue;
            }
            let size = allocated(&m);
            state.touch(&n, size);
        }
        if interrupted {
            fs::remove_file(self.directory().join(TEMP))?;
        }
        self.trim(&mut state, 0)?;
        PEAK_DISK.fetch_max(state.bytes + allocated(&self.dir.metadata()?), Relaxed);
        Ok(())
    }

    pub fn usage(&self) -> u64 {
        self.state.lock().unwrap().bytes + self.dir.metadata().map_or(0, |m| allocated(&m))
    }
    fn trim(&self, s: &mut State, extra: u64) -> io::Result<()> {
        // The directory itself can grow as entries are added.
        let dir_size = allocated(&self.dir.metadata()?);
        while s.bytes.saturating_add(dir_size).saturating_add(extra) > self.limit {
            let victim = &s.lru.first().ok_or_else(|| io::Error::other("no space"))?.2;
            if let Err(e) = fs::remove_file(self.directory().join(victim)) {
                if e.kind() != io::ErrorKind::NotFound {
                    return Err(e);
                }
            }
            s.bytes -= s.entries.remove(victim).unwrap().0;
            s.lru.pop_first();
            count(&EVICTIONS);
        }
        Ok(())
    }
    fn free(&self) -> io::Result<(u64, u64)> {
        #[cfg(target_os = "linux")]
        {
            let mut v = std::mem::MaybeUninit::uninit();
            // SAFETY: valid directory descriptor and writable output structure.
            if unsafe { libc::fstatvfs(self.dir.as_raw_fd(), v.as_mut_ptr()) } != 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: fstatvfs succeeded.
            let v = unsafe { v.assume_init() };
            Ok((v.f_bavail.saturating_mul(v.f_frsize), v.f_frsize.max(4096)))
        }
        #[cfg(not(target_os = "linux"))]
        Err(io::Error::other("unsupported filesystem"))
    }

    pub fn get(&self, part: Part, k: &Key) -> Option<Vec<u8>> {
        let n = name(part, k);
        let mut state = self.state.lock().unwrap();
        let size = state.entries.get(&n)?.0;
        state.touch(&n, size);
        let read = || -> Option<Vec<u8>> {
            let mut options = OpenOptions::new();
            #[cfg(target_os = "linux")]
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            let mut file = options.read(true).open(self.directory().join(&n)).ok()?;
            let m = file.metadata().ok()?;
            let mut header = [0u8; HEADER as usize];
            file.read_exact(&mut header).ok()?;
            let len = u64::from_le_bytes(header[8..16].try_into().ok()?);
            if !m.is_file() || &header[..8] != MAGIC || len > MAX || len + HEADER != m.len() {
                return None;
            }
            let mut body = vec![0; len as usize];
            file.read_exact(&mut body).ok()?;
            (key(&[n.as_bytes(), &body]) == header[16..]).then_some(body)
        };
        // Serialize against eviction until the bytes are copied out.
        let result = read();
        drop(state);
        if result.is_none() {
            count(&CORRUPT);
        }
        result
    }

    pub fn put(&self, part: Part, k: &Key, data: &[u8]) {
        let len = data.len() as u64;
        if len > MAX || len + HEADER > self.limit {
            count(&SKIPS);
            return;
        }
        let n = name(part, k);
        let digest = key(&[n.as_bytes(), data]);
        let mut s = self.state.lock().unwrap();
        if s.retry.is_some_and(|t| t > Instant::now()) {
            count(&SKIPS);
            return;
        }
        let mut publish = || -> io::Result<()> {
            let (free, block) = self.free()?;
            let charge = (len + HEADER).div_ceil(block) * block;
            if charge > self.limit || free < self.floor.saturating_add(charge) {
                count(&SKIPS);
                return Ok(());
            }
            // One writer holds the store mutex through publish. Reserve the
            // entire temporary file before creating it, including replacement.
            self.trim(&mut s, charge)?;
            let tmp = self.directory().join(TEMP);
            let mut options = OpenOptions::new();
            #[cfg(target_os = "linux")]
            options.mode(0o600);
            let mut file = options.write(true).create_new(true).open(&tmp)?;
            let mut write = || -> io::Result<u64> {
                file.write_all(MAGIC)?;
                file.write_all(&len.to_le_bytes())?;
                file.write_all(&digest)?;
                file.write_all(data)?;
                let actual = allocated(&file.metadata()?).max(charge);
                self.trim(&mut s, actual)?;
                PEAK_DISK.fetch_max(s.bytes + allocated(&self.dir.metadata()?) + actual, Relaxed);
                fs::rename(&tmp, self.directory().join(&n))?;
                Ok(actual)
            };
            let actual = write().inspect_err(|_| {
                let _ = fs::remove_file(&tmp);
            })?;
            s.touch(&n, actual);
            count(&WRITES);
            Ok(())
        };
        if let Err(e) = publish() {
            count(&WRITE_ERRORS);
            tracing::warn!("Disk cache write skipped: {e}");
            s.retry = Some(Instant::now() + Duration::from_secs(10))
        }
    }
}
