//! What takes the space on a disk, for plugins with `permissions.diskUsage`. A scan reads each folder, sizes the
//! files in it and walks its subfolders on a pool of threads, then folds them into a tree that keeps only what is big
//! enough to draw. Sizes are what the files take on disk, like `du`.

use std::{
    ffi::OsString,
    fs::{self, Metadata},
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

use std::collections::HashMap;
#[cfg(unix)]
use std::{collections::HashSet, os::unix::fs::MetadataExt};

use rayon::prelude::*;
use serde::Serialize;

/// The deepest a scan keeps entries, and the most it returns.
pub const MAX_DEPTH: u32 = 64;
pub const MAX_ENTRIES: usize = 100_000;
/// The most paths `find` returns.
pub const MAX_FOUND: usize = 10_000;
/// Measured on a home folder of 4.5 million entries on an 8-core Mac: 8 threads took 48 s and 150 s of CPU, 4 took 62 s and
/// 106 s, 2 took 103 s and 85 s. Past 4 the threads mostly wait on each other in the file system, and burn CPU doing it.
const MAX_THREADS: usize = 4;
/// The most entries the scans kept for `Options::reuse` hold together, about 20 MB.
const CACHE_ENTRIES: usize = 150_000;
/// The least size a scan keeps for `Options::reuse`, below what it returns. A home folder of 4.5 million entries has
/// 130,000 of 256 KiB or more, and 320,000 of 64 KiB or more, which took 60 MB more at the peak of its walk.
const CACHE_FLOOR: u64 = 256 * 1024;
/// How much coarser than `min_bytes` a kept scan may be and still answer a scan with `Options::reuse`.
const REUSE_COARSER: u64 = 4;
/// Files smaller than this aren't asked whether they share blocks with a clone, see `counted`.
#[cfg(target_os = "macos")]
const CLONE_CHECK_MIN: u64 = 64 * 1024;
const REPORT_EVERY: Duration = Duration::from_millis(200);
const STOPPED: &str = "The scan was stopped";

/// What a scan keeps: entries of at least `min_bytes`, down `depth` levels, and no more than `max_entries` of them.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub min_bytes: u64,
    pub depth: u32,
    pub max_entries: usize,
    /// Answers from an earlier scan of a folder that holds `path` instead of walking it again, when one is kept and is
    /// at most `REUSE_COARSER` times coarser than `min_bytes`. What is gone from the disk since is left out, and the
    /// floor is the earlier scan's when that is above `min_bytes`. With `depth` 1, the folders the earlier scan sized
    /// aren't walked again.
    pub reuse: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { min_bytes: 1 << 20, depth: MAX_DEPTH, max_entries: 20_000, reuse: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Dir,
    File,
    /// A symbolic link, never followed.
    Link,
    /// A socket, a device and the like.
    Other,
}

/// The entries of a folder that were too small or too deep to keep, together.
#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct Smaller {
    pub size: u64,
    pub items: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// The scan's root has its full path instead.
    pub name: String,
    /// Bytes on disk. A folder's has everything in it.
    pub size: u64,
    pub kind: Kind,
    /// A folder's files and folders at any depth, kept or folded.
    pub items: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Entry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smaller: Option<Smaller>,
    /// A folder that couldn't be opened: its size is its own, and what is in it is unknown.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub restricted: bool,
}

impl Entry {
    fn new(kind: Kind, size: u64) -> Self {
        Self { name: String::new(), size, kind, items: 0, children: Vec::new(), smaller: None, restricted: false }
    }

    /// Counts a child that isn't kept: `items` of it, and all of them take `size`.
    fn fold(&mut self, size: u64, items: u64) {
        let smaller = self.smaller.get_or_insert_with(Smaller::default);
        smaller.size += size;
        smaller.items += items;
    }
}

#[derive(Debug, Serialize)]
pub struct Scan {
    pub root: Entry,
    /// The least size an entry needed to be kept: `min_bytes`, or more when `max_entries` made it rise.
    pub floor: u64,
    /// Files and folders scanned, the root included.
    pub entries: u64,
    /// Folders that couldn't be opened.
    pub restricted: u64,
    pub ms: u64,
}

/// What `find` came back with.
#[derive(Debug, Serialize)]
pub struct Found {
    /// Full paths, sorted. With `MAX_FOUND` of them the search stopped there, and there may be more.
    pub paths: Vec<String>,
    /// Files and folders looked at, the root included.
    pub entries: u64,
    /// Folders that couldn't be opened.
    pub restricted: u64,
    pub ms: u64,
}

/// How far a scan has got.
#[derive(Debug, Serialize)]
pub struct Progress {
    pub entries: u64,
    pub bytes: u64,
    /// A folder it is reading.
    pub path: String,
}

/// What every thread of one scan shares.
struct Walk<'a> {
    floor: u64,
    depth: u32,
    cancel: &'a AtomicBool,
    /// The volume the scan stays on.
    volume: u64,
    /// A folder the scan leaves out, see `skipped`.
    skip: Option<PathBuf>,
    /// Files with several hard links that were already counted, by volume and inode.
    #[cfg(unix)]
    linked: Mutex<HashSet<(u64, u64)>>,
    /// APFS clone ids already counted in full, see `cloned`.
    #[cfg(target_os = "macos")]
    clones: Mutex<HashSet<u64>>,
    /// Folders in the root that a kept scan already sized, by name: they aren't walked again, see `Options::reuse`.
    known: HashMap<&'a str, &'a Entry>,
    pulse: Pulse,
}

/// What a walk tells `progress` while it runs.
struct Pulse {
    entries: AtomicU64,
    bytes: AtomicU64,
    restricted: AtomicU64,
    /// Set by the reporter when it wants a fresh `path`: the next folder a thread opens gives it, so the walk
    /// pays nothing per folder in between.
    want_path: AtomicBool,
    path: Mutex<String>,
}

impl Pulse {
    /// `entries` and `bytes` are what the root counts for.
    fn new(entries: u64, bytes: u64) -> Self {
        Self {
            entries: AtomicU64::new(entries),
            bytes: AtomicU64::new(bytes),
            restricted: AtomicU64::new(0),
            want_path: AtomicBool::new(true),
            path: Mutex::new(String::new()),
        }
    }

    fn note(&self, dir: &Path) {
        if self.want_path.load(Ordering::Relaxed) && self.want_path.swap(false, Ordering::Relaxed) {
            if let Ok(mut path) = self.path.try_lock() {
                *path = dir.to_string_lossy().into_owned();
            }
        }
    }

    fn snapshot(&self) -> Progress {
        Progress { entries: self.entries.load(Ordering::Relaxed), bytes: self.bytes.load(Ordering::Relaxed), path: self.path.lock().unwrap().clone() }
    }
}

impl<'a> Walk<'a> {
    fn new(floor: u64, depth: u32, cancel: &'a AtomicBool, root: &Path, meta: &Metadata, known: HashMap<&'a str, &'a Entry>) -> Self {
        Self {
            floor,
            depth,
            cancel,
            volume: volume(meta),
            skip: skipped(root),
            #[cfg(unix)]
            linked: Mutex::new(HashSet::new()),
            #[cfg(target_os = "macos")]
            clones: Mutex::new(HashSet::new()),
            known,
            pulse: Pulse::new(1, allocated(meta)),
        }
    }

    /// Everything under `dir`, whose own blocks are `own` and which is `depth` levels under the root. A folder
    /// that can't be opened comes back restricted. The caller fills in the name.
    fn folder(&self, dir: &Path, depth: u32, own: u64) -> Entry {
        let mut out = Entry::new(Kind::Dir, own);
        if self.cancel.load(Ordering::Relaxed) {
            return out;
        }
        let Ok(read) = fs::read_dir(dir) else {
            self.pulse.restricted.fetch_add(1, Ordering::Relaxed);
            out.restricted = true;
            return out;
        };
        self.pulse.note(dir);
        // Its entries are one level deeper.
        let keep = depth < self.depth;
        let mut subdirs: Vec<(PathBuf, u64)> = Vec::new();
        let (mut seen, mut bytes) = (0, 0);
        for (n, entry) in read.flatten().enumerate() {
            // One folder can hold tens of thousands of entries, and a stop shouldn't wait for all of them.
            if n % 1024 == 1023 && self.cancel.load(Ordering::Relaxed) {
                return out;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let kind = kind_of(&meta);
            if kind == Kind::Dir {
                if volume(&meta) != self.volume {
                    continue;
                }
                let path = entry.path();
                if self.skip.as_deref() == Some(path.as_path()) {
                    continue;
                }
                let name = entry.file_name();
                if let Some(sized) = name.to_str().filter(|_| depth == 0).and_then(|name| self.known.get(name)) {
                    let kid = trimmed(sized, self.floor, self.depth.saturating_sub(1));
                    (seen, bytes) = (seen + 1, bytes + kid.size);
                    self.add(&mut out, keep, kid, || name.to_string_lossy().into_owned());
                    continue;
                }
                let own = allocated(&meta);
                (seen, bytes) = (seen + 1, bytes + own);
                subdirs.push((path, own));
                continue;
            }
            let size = self.counted(&entry.path(), &meta);
            (seen, bytes) = (seen + 1, bytes + size);
            out.size += size;
            out.items += 1;
            if keep && size >= self.floor {
                let name = entry.file_name().to_string_lossy().into_owned();
                out.children.push(Entry { name, items: 0, ..Entry::new(kind, size) });
            } else {
                out.fold(size, 1);
            }
        }
        self.pulse.entries.fetch_add(seen, Ordering::Relaxed);
        self.pulse.bytes.fetch_add(bytes, Ordering::Relaxed);
        let kids: Vec<Entry> = subdirs.par_iter().map(|(path, own)| self.folder(path, depth + 1, *own)).collect();
        for ((path, _), kid) in subdirs.iter().zip(kids) {
            self.add(&mut out, keep, kid, || path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        }
        out.children.sort_unstable_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        out
    }

    /// Adds `kid`, a folder in `out`: kept, with its name, when `keep` and it is big enough or restricted, else folded.
    fn add(&self, out: &mut Entry, keep: bool, kid: Entry, name: impl FnOnce() -> String) {
        out.size += kid.size;
        out.items += kid.items + 1;
        if keep && (kid.size >= self.floor || kid.restricted) {
            out.children.push(Entry { name: name(), ..kid });
        } else {
            out.fold(kid.size, kid.items + 1);
        }
    }

    /// What a file adds to the total: a file with several hard links only the first time one of them is seen.
    #[cfg(unix)]
    fn counted(&self, #[allow(unused_variables)] path: &Path, meta: &Metadata) -> u64 {
        if meta.nlink() > 1 && !self.linked.lock().unwrap().insert((meta.dev(), meta.ino())) {
            return 0;
        }
        // One more call per file doubled a scan, and small files hold little of what clones share.
        #[cfg(target_os = "macos")]
        if meta.is_file() && allocated(meta) >= CLONE_CHECK_MIN {
            if let Some(clone) = cloned(path) {
                // The blocks a file shares with its clones count once, with the first of them seen. du counts them
                // every time, so 78 clones of a 1.5 GB app came to 118 GB.
                return if self.clones.lock().unwrap().insert(clone.id) { allocated(meta) } else { clone.private };
            }
        }
        allocated(meta)
    }

    #[cfg(not(unix))]
    fn counted(&self, _path: &Path, meta: &Metadata) -> u64 {
        allocated(meta)
    }
}

/// An APFS file that may share blocks with a clone: the id its pure clones share, and its bytes no clone shares.
#[cfg(target_os = "macos")]
struct Shared {
    id: u64,
    private: u64,
}

/// What APFS says about `path`'s shared blocks, or `None` when it shares none or the volume can't tell (`getattrlist`
/// with `ATTR_CMNEXT_EXT_FLAGS`, `ATTR_CMNEXT_CLONEID` and `ATTR_CMNEXT_PRIVATESIZE`, see `man getattrlist`).
#[cfg(target_os = "macos")]
fn cloned(path: &Path) -> Option<Shared> {
    use std::os::unix::ffi::OsStrExt;
    /// `sys/stat.h`: the file may share blocks with another file, like a clone.
    const EF_MAY_SHARE_BLOCKS: u64 = 0x1;
    let want = libc::ATTR_CMNEXT_PRIVATESIZE | libc::ATTR_CMNEXT_CLONEID | libc::ATTR_CMNEXT_EXT_FLAGS;
    let mut list = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS,
        volattr: 0,
        dirattr: 0,
        fileattr: 0,
        forkattr: want,
    };
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // u32 length, the five returned attribute groups, then each value in bit order: private size, clone id, flags.
    let mut buf = [0u8; 4 + 20 + 3 * 8];
    let options = libc::FSOPT_NOFOLLOW | libc::FSOPT_ATTR_CMN_EXTENDED | libc::FSOPT_PACK_INVAL_ATTRS;
    // SAFETY: `list` and `buf` are live for the call and `buf.len()` is the buffer's size.
    let r = unsafe { libc::getattrlist(c_path.as_ptr(), (&raw mut list).cast(), buf.as_mut_ptr().cast(), buf.len(), options) };
    if r != 0 {
        return None;
    }
    let word = |at: usize| u64::from_ne_bytes(buf[at..at + 8].try_into().unwrap());
    let returned = u32::from_ne_bytes(buf[20..24].try_into().unwrap());
    let (private, id, flags) = (word(24), word(32), word(40));
    (returned & want == want && flags & EF_MAY_SHARE_BLOCKS != 0).then_some(Shared { id, private })
}

/// Bytes a file takes on disk, like `du`: its allocated blocks.
#[cfg(unix)]
fn allocated(meta: &Metadata) -> u64 {
    meta.blocks() * 512
}

#[cfg(not(unix))]
fn allocated(meta: &Metadata) -> u64 {
    meta.len()
}

#[cfg(unix)]
fn volume(meta: &Metadata) -> u64 {
    meta.dev()
}

/// Elsewhere every folder counts as on the volume the scan started on.
#[cfg(not(unix))]
fn volume(_: &Metadata) -> u64 {
    0
}

fn kind_of(meta: &Metadata) -> Kind {
    let kind = meta.file_type();
    if kind.is_dir() {
        Kind::Dir
    } else if kind.is_file() {
        Kind::File
    } else if kind.is_symlink() {
        Kind::Link
    } else {
        Kind::Other
    }
}

/// On macOS `/System/Volumes/Data` is on the same volume as `/`, which already reaches everything in it through
/// firmlinks, so a scan of `/` that walked it would count every file twice. A scan of `/System` would walk the whole
/// disk through it, so it is skipped from every folder above it too. A scan of `/System/Volumes` itself walks it.
#[cfg(target_os = "macos")]
fn skipped(root: &Path) -> Option<PathBuf> {
    let volumes = Path::new("/System/Volumes");
    (volumes.starts_with(root) && root != volumes).then(|| volumes.to_owned())
}

#[cfg(not(target_os = "macos"))]
fn skipped(_: &Path) -> Option<PathBuf> {
    None
}

/// `~` and `~/...` are the home folder, and anything else has to be absolute.
fn expand(path: &str) -> Result<PathBuf, String> {
    let home = || dirs::home_dir().ok_or_else(|| "Couldn't find your home folder".to_string());
    let full = match path.strip_prefix('~') {
        Some("") => home()?,
        // Joined to a folder on Windows, `\\server\share` would replace it.
        Some(rest) if rest.starts_with('/') => home()?.join(rest.trim_start_matches(|c| c == '/' || cfg!(windows) && c == '\\')),
        _ => PathBuf::from(path),
    };
    if !full.is_absolute() {
        return Err(format!("{path} isn't an absolute path"));
    }
    // Without a trailing slash or a doubled one, so the root's name matches the paths of what is under it.
    Ok(full.components().collect())
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).min(MAX_THREADS)
}

/// The file or folder `path` names, with its metadata. A link given as the root, like `/tmp`, is the folder it points
/// to. Links inside are never followed.
fn resolve(path: &str) -> Result<(PathBuf, Metadata), String> {
    let asked = expand(path)?;
    let unreadable = |root: &Path, e: io::Error| match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => format!("There's no file or folder at {}", root.display()),
        _ => format!("Couldn't read {}: {e}", root.display()),
    };
    // The real path, with `..` and every link on the way resolved, and a link given as the root, like `/tmp`, followed:
    // a plugin acts on the paths a scan names, so they have to name what the system would act on. Links inside are
    // never followed. Without Windows' `\\?\`, which the plugin's programs and the shell can't read.
    let root = dunce::canonicalize(&asked).map_err(|e| unreadable(&asked, e))?;
    let meta = fs::symlink_metadata(&root).map_err(|e| unreadable(&root, e))?;
    Ok((root, meta))
}

/// Keeps a scan thread from making macOS download a cloud folder's files (iCloud Drive, a File Provider) just to list
/// them, as `du` does before it walks: a scan shouldn't change what is on the disk. The thread's own policy, so the rest of
/// Wings is left as it is.
#[cfg(target_os = "macos")]
fn no_downloads() {
    // sys/resource.h; the libc crate doesn't bind setiopolicy_np.
    const IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES: libc::c_int = 3;
    const IOPOL_SCOPE_THREAD: libc::c_int = 1;
    const IOPOL_MATERIALIZE_DATALESS_FILES_OFF: libc::c_int = 1;
    extern "C" {
        fn setiopolicy_np(iotype: libc::c_int, scope: libc::c_int, policy: libc::c_int) -> libc::c_int;
    }
    // SAFETY: plain integers in, and it only sets the calling thread's policy.
    unsafe { setiopolicy_np(IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, IOPOL_SCOPE_THREAD, IOPOL_MATERIALIZE_DATALESS_FILES_OFF) };
}

#[cfg(not(target_os = "macos"))]
fn no_downloads() {}

/// Runs `work` on a pool of scan threads, and calls `progress` with what `pulse` says about five times a second
/// while it runs.
fn on_pool<T: Send>(pulse: &Pulse, progress: &(impl Fn(&Progress) + Sync), work: impl FnOnce() -> T + Send) -> Result<T, String> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads())
        .thread_name(|i| format!("disk-scan-{i}"))
        .start_handler(|_| no_downloads())
        .build()
        .map_err(|e| format!("Couldn't start the scan: {e}"))?;
    let (done, finished) = mpsc::channel::<()>();
    Ok(std::thread::scope(|scope| {
        scope.spawn(move || loop {
            pulse.want_path.store(true, Ordering::Relaxed);
            if !matches!(finished.recv_timeout(REPORT_EVERY), Err(mpsc::RecvTimeoutError::Timeout)) {
                break;
            }
            progress(&pulse.snapshot());
        });
        let out = pool.install(work);
        // The reporter's wait ends as the channel closes.
        drop(done);
        out
    }))
}

/// Scans a file, folder or disk. Calls `progress` about five times a second while it runs, and stops with an error
/// once `cancel` is set. The scan stays on the volume `path` is on and never follows a link.
pub fn scan(path: &str, options: Options, cancel: &AtomicBool, progress: impl Fn(&Progress) + Sync) -> Result<Scan, String> {
    let start = Instant::now();
    let (root, meta) = resolve(path)?;
    let name = root.to_string_lossy().into_owned();
    if cancel.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    let held = if options.reuse && meta.is_dir() { held(&root) } else { None };
    if let Some(held) = held.as_ref().filter(|held| held.floor <= options.min_bytes.saturating_mul(REUSE_COARSER)) {
        return reused(held, &root, name, &options, cancel, &progress, start);
    }
    // A whole folder walked is kept finer than asked, for a later scan of a folder in it. A walk that a kept scan already
    // holds isn't, so it doesn't push that scan out.
    let keep = meta.is_dir() && options.depth == MAX_DEPTH && held.is_none();
    let floor = if keep { options.min_bytes.min(CACHE_FLOOR.max(options.min_bytes / 16)) } else { options.min_bytes };
    let known = match &held {
        Some(held) if options.depth == 1 => {
            held.entry().children.iter().filter(|c| c.kind == Kind::Dir && !c.restricted).map(|c| (c.name.as_str(), c)).collect()
        }
        _ => HashMap::new(),
    };
    let walk = Walk::new(floor, options.depth, cancel, &root, &meta, known);
    let mut tree = if meta.is_dir() {
        let own = allocated(&meta);
        on_pool(&walk.pulse, &progress, || walk.folder(&root, 0, own))?
    } else {
        Entry::new(kind_of(&meta), allocated(&meta))
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    tree.name = name;
    let mut least = options.min_bytes;
    if keep {
        let kept_floor = fit(&mut tree, floor, CACHE_ENTRIES);
        // Over the budget, the kept floor can rise past `min_bytes`, and what it pruned isn't in the answer either.
        least = least.max(kept_floor);
        let answer = trimmed(&tree, least, MAX_DEPTH);
        remember(root, std::mem::replace(&mut tree, answer), kept_floor);
    }
    let floor = fit(&mut tree, least, options.max_entries);
    Ok(Scan {
        root: tree,
        floor,
        entries: walk.pulse.entries.load(Ordering::Relaxed),
        restricted: walk.pulse.restricted.load(Ordering::Relaxed),
        ms: u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX),
    })
}

/// What every thread of one search shares.
struct Seek<'a> {
    names: Vec<OsString>,
    /// Folders it doesn't open, by name, wherever they are.
    skip_names: Vec<OsString>,
    cancel: &'a AtomicBool,
    volume: u64,
    skip: Option<PathBuf>,
    pulse: Pulse,
    found: Mutex<Vec<String>>,
    /// How many paths it keeps.
    cap: usize,
    /// Set once `found` has `cap` paths, so the threads stop walking.
    full: AtomicBool,
}

impl Seek<'_> {
    /// Looks in `dir` for what is wanted, then in its subfolders. A match isn't opened, nor is a skipped name, a link
    /// or a folder on another volume. The listing says what an entry is, so only a folder costs a `stat`.
    fn folder(&self, dir: &Path) {
        if self.cancel.load(Ordering::Relaxed) || self.full.load(Ordering::Relaxed) {
            return;
        }
        let Ok(read) = fs::read_dir(dir) else {
            self.pulse.restricted.fetch_add(1, Ordering::Relaxed);
            return;
        };
        self.pulse.note(dir);
        let mut subdirs: Vec<PathBuf> = Vec::new();
        let mut seen = 0;
        for (n, entry) in read.flatten().enumerate() {
            // One folder can hold tens of thousands of entries, and a stop shouldn't wait for all of them.
            if n % 1024 == 1023 && self.cancel.load(Ordering::Relaxed) {
                return;
            }
            let name = entry.file_name();
            if self.names.contains(&name) {
                seen += 1;
                self.keep(entry.path());
                continue;
            }
            let Ok(kind) = entry.file_type() else { continue };
            if !kind.is_dir() || self.skip_names.contains(&name) {
                seen += 1;
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if volume(&meta) != self.volume {
                continue;
            }
            let path = entry.path();
            if self.skip.as_deref() == Some(path.as_path()) {
                continue;
            }
            seen += 1;
            subdirs.push(path);
        }
        self.pulse.entries.fetch_add(seen, Ordering::Relaxed);
        subdirs.par_iter().for_each(|path| self.folder(path));
    }

    fn keep(&self, path: PathBuf) {
        let mut found = self.found.lock().unwrap();
        if found.len() < self.cap {
            found.push(path.to_string_lossy().into_owned());
        }
        if found.len() >= self.cap {
            self.full.store(true, Ordering::Relaxed);
        }
    }
}

/// Looks under a folder or a disk for files, folders and links named exactly one of `names`, and returns their full
/// paths, sorted. It never opens a match, a folder named in `skip`, a link or a folder on another volume, and reads only
/// the folders' listings, with no `stat` for a file. The root's own name isn't tested. At most `MAX_FOUND` paths come
/// back: when that many are found it stops, so there may be more. Roots, progress and stopping are as in `scan`;
/// `Progress.bytes` stays 0.
pub fn find(path: &str, names: &[String], skip: &[String], cancel: &AtomicBool, progress: impl Fn(&Progress) + Sync) -> Result<Found, String> {
    search(path, names, skip, MAX_FOUND, cancel, progress)
}

fn search(path: &str, names: &[String], skip: &[String], cap: usize, cancel: &AtomicBool, progress: impl Fn(&Progress) + Sync) -> Result<Found, String> {
    let start = Instant::now();
    let (root, meta) = resolve(path)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    let seek = Seek {
        names: names.iter().map(OsString::from).collect(),
        skip_names: skip.iter().map(OsString::from).collect(),
        cancel,
        volume: volume(&meta),
        skip: skipped(&root),
        pulse: Pulse::new(1, 0),
        found: Mutex::new(Vec::new()),
        cap,
        full: AtomicBool::new(false),
    };
    if meta.is_dir() {
        on_pool(&seek.pulse, &progress, || seek.folder(&root))?;
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    let mut paths = seek.found.into_inner().unwrap();
    paths.sort_unstable();
    Ok(Found {
        paths,
        entries: seek.pulse.entries.load(Ordering::Relaxed),
        restricted: seek.pulse.restricted.load(Ordering::Relaxed),
        ms: u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX),
    })
}

/// Keeps at most `max` entries under the root: when more passed `floor`, it rises to just above the size of the
/// first one that doesn't fit, and everything under that goes into its folder's `smaller`. A child is never bigger
/// than its folder, so no kept entry is left under one that went. Returns the floor.
fn fit(root: &mut Entry, floor: u64, max: usize) -> u64 {
    let mut sizes = Vec::new();
    sizes_under(root, &mut sizes);
    if sizes.len() <= max {
        return floor;
    }
    let (_, cutoff, _) = sizes.select_nth_unstable_by(max, |a, b| b.cmp(a));
    let raised = *cutoff + 1;
    prune(root, raised);
    floor.max(raised)
}

fn sizes_under(entry: &Entry, sizes: &mut Vec<u64>) {
    for child in &entry.children {
        sizes.push(child.size);
        sizes_under(child, sizes);
    }
}

fn prune(entry: &mut Entry, floor: u64) {
    let Entry { children, smaller, .. } = entry;
    children.retain_mut(|child| {
        if child.size >= floor {
            prune(child, floor);
            return true;
        }
        let smaller = smaller.get_or_insert_with(Smaller::default);
        smaller.size += child.size;
        smaller.items += child.items + 1;
        false
    });
}

/// A copy of `entry` with what is under `floor` or deeper than `levels` folded into its folders' `smaller`, as a scan with
/// that floor and depth would have kept it.
fn trimmed(entry: &Entry, floor: u64, levels: u32) -> Entry {
    let mut out =
        Entry { name: entry.name.clone(), items: entry.items, smaller: entry.smaller, restricted: entry.restricted, ..Entry::new(entry.kind, entry.size) };
    for child in &entry.children {
        if levels > 0 && (child.size >= floor || child.restricted) {
            out.children.push(trimmed(child, floor, levels - 1));
        } else {
            out.fold(child.size, child.items + 1);
        }
    }
    out
}

/// A whole folder's walk, kept for `Options::reuse`.
struct Kept {
    root: PathBuf,
    tree: Arc<Entry>,
    /// The least size it kept an entry at.
    floor: u64,
    /// The entries under its root.
    entries: usize,
}

/// The kept walks, oldest first.
static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

/// Keeps `tree`, the walk of `root` down to `floor`, in place of kept walks of `root` or a folder in it, and of the oldest
/// others while they are over `CACHE_ENTRIES` together.
fn remember(root: PathBuf, tree: Entry, floor: u64) {
    let entries = count(&tree);
    let mut kept = KEPT.lock().unwrap();
    kept.retain(|k| !k.root.starts_with(&root));
    kept.push(Kept { root, tree: Arc::new(tree), floor, entries });
    let mut total: usize = kept.iter().map(|k| k.entries).sum();
    while total > CACHE_ENTRIES && kept.len() > 1 {
        total -= kept.remove(0).entries;
    }
}

fn count(entry: &Entry) -> usize {
    entry.children.iter().map(|child| 1 + count(child)).sum()
}

/// A folder a kept walk holds: the walk's tree, the names from its root down to the folder, and its floor.
struct Held {
    tree: Arc<Entry>,
    names: Vec<String>,
    floor: u64,
}

impl Held {
    fn entry(&self) -> &Entry {
        self.names.iter().fold(&*self.tree, |entry, name| entry.children.iter().find(|c| c.name == *name).expect("found by `held`"))
    }
}

/// The newest kept walk that holds the folder at `path` with what is in it: not one it folded, or couldn't open.
fn held(path: &Path) -> Option<Held> {
    let kept = KEPT.lock().unwrap();
    kept.iter().rev().find_map(|k| {
        let names: Vec<String> = path.strip_prefix(&k.root).ok()?.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let mut entry = &*k.tree;
        for name in &names {
            entry = entry.children.iter().find(|c| c.name == *name)?;
        }
        (entry.kind == Kind::Dir && !entry.restricted).then(|| Held { tree: k.tree.clone(), names, floor: k.floor })
    })
}

/// A scan of `root` answered from the kept walk that holds it, without what is gone from the disk since.
fn reused(
    held: &Held,
    root: &Path,
    name: String,
    options: &Options,
    cancel: &AtomicBool,
    progress: &(impl Fn(&Progress) + Sync),
    start: Instant,
) -> Result<Scan, String> {
    let least = options.min_bytes.max(held.floor);
    let mut tree = trimmed(held.entry(), least, options.depth);
    on_pool(&Pulse::new(1, 0), progress, || drop_missing(root, &mut tree))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    tree.name = name;
    let floor = fit(&mut tree, least, options.max_entries);
    Ok(Scan { entries: tree.items + 1, restricted: restricted(&tree), root: tree, floor, ms: u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX) })
}

/// Takes out of `entry`, the folder at `dir`, the entries no longer on the disk, like what moved to the Trash after the walk
/// it was kept from, and returns their bytes and items.
fn drop_missing(dir: &Path, entry: &mut Entry) -> (u64, u64) {
    let gone: Vec<Option<(u64, u64)>> = entry
        .children
        .par_iter_mut()
        .map(|child| {
            let path = dir.join(&child.name);
            fs::symlink_metadata(&path).ok()?;
            Some(if child.kind == Kind::Dir { drop_missing(&path, child) } else { (0, 0) })
        })
        .collect();
    let (mut size, mut items) = (0, 0);
    let mut gone = gone.into_iter();
    entry.children.retain(|child| match gone.next().expect("one per child") {
        // Still there: what went from inside it.
        Some((s, i)) => {
            (size, items) = (size + s, items + i);
            true
        }
        None => {
            (size, items) = (size + child.size, items + child.items + 1);
            false
        }
    });
    entry.size -= size;
    entry.items -= items;
    entry.children.sort_unstable_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
    (size, items)
}

fn restricted(entry: &Entry) -> u64 {
    entry.children.iter().map(|child| u64::from(child.restricted) + restricted(child)).sum()
}

/// The scans running, by `<plugin id>:<token>`, so a plugin can stop one it started.
static RUNNING: Mutex<Vec<(String, Arc<AtomicBool>)>> = Mutex::new(Vec::new());

/// A scan's stop flag, listed in `RUNNING` until this drops.
pub struct Running {
    key: String,
    flag: Arc<AtomicBool>,
}

impl Running {
    pub fn new(key: String) -> Self {
        let flag = Arc::new(AtomicBool::new(false));
        RUNNING.lock().unwrap().push((key.clone(), flag.clone()));
        Self { key, flag }
    }

    pub fn flag(&self) -> &AtomicBool {
        &self.flag
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.lock().unwrap().retain(|(key, flag)| !(*key == self.key && Arc::ptr_eq(flag, &self.flag)));
    }
}

/// Stops the scans listed under `key`. A key nothing is listed under is fine: the scan may have just finished.
pub fn stop(key: &str) {
    for (_, flag) in RUNNING.lock().unwrap().iter().filter(|(k, _)| k == key) {
        flag.store(true, Ordering::Relaxed);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Medium {
    Ssd,
    Hdd,
    Unknown,
}

/// A mounted disk.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Disk {
    pub name: String,
    pub mount: String,
    pub fs: String,
    pub kind: Medium,
    pub removable: bool,
    pub read_only: bool,
    pub total: u64,
    /// Bytes free. On macOS that counts what the system can purge as free, like Finder.
    pub free: u64,
}

/// The volumes macOS keeps under `/System/Volumes` aren't disks you'd see in Finder. Its startup disk shows twice:
/// as `/` and as `/System/Volumes/Data`, with the same sizes.
fn is_internal(mount: &Path) -> bool {
    mount.starts_with("/System/Volumes")
}

/// The disks that are mounted, the startup disk first.
pub fn disks() -> Vec<Disk> {
    let mut found: Vec<Disk> = sysinfo::Disks::new_with_refreshed_list()
        .list()
        .iter()
        .filter(|disk| !is_internal(disk.mount_point()))
        .map(|disk| Disk {
            name: disk.name().to_string_lossy().into_owned(),
            mount: disk.mount_point().to_string_lossy().into_owned(),
            fs: disk.file_system().to_string_lossy().into_owned(),
            kind: match disk.kind() {
                sysinfo::DiskKind::SSD => Medium::Ssd,
                sysinfo::DiskKind::HDD => Medium::Hdd,
                sysinfo::DiskKind::Unknown(_) => Medium::Unknown,
            },
            removable: disk.is_removable(),
            read_only: disk.is_read_only(),
            total: disk.total_space(),
            free: disk.available_space(),
        })
        .collect();
    // Stable, so the rest stay in the order sysinfo lists them.
    found.sort_by_key(|disk| disk.mount != "/");
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own in the temp dir, removed when it drops.
    struct Tree(PathBuf);

    impl Tree {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("wings-disk-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            // A scan names its root by its real path, and macOS's temp folder is under `/var`, a link to `/private/var`.
            Self(dunce::canonicalize(&dir).unwrap())
        }

        /// A file of `kib` KiB at `path` under the tree, with the folders above it.
        fn file(&self, path: &str, kib: usize) -> PathBuf {
            let full = self.0.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(&full, vec![7u8; kib * 1024]).unwrap();
            full
        }

        fn scan(&self, options: Options) -> Scan {
            self.scan_at(&self.0, options)
        }

        fn scan_at(&self, path: &Path, options: Options) -> Scan {
            scan(path.to_str().unwrap(), options, &AtomicBool::new(false), |_| {}).unwrap()
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn keep_all() -> Options {
        Options { min_bytes: 0, ..Options::default() }
    }

    /// What `path` itself takes on disk.
    fn own(path: &Path) -> u64 {
        allocated(&fs::symlink_metadata(path).unwrap())
    }

    /// What `path` and everything under it take on disk, and how many files and folders are under it, counted the
    /// plain way: one `lstat` per entry, no threads.
    #[cfg(unix)]
    fn on_disk(path: &Path) -> (u64, u64) {
        let (mut bytes, mut items) = (own(path), 0);
        if fs::symlink_metadata(path).unwrap().is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                let (b, i) = on_disk(&entry.unwrap().path());
                bytes += b;
                items += i + 1;
            }
        }
        (bytes, items)
    }

    #[cfg(unix)]
    #[test]
    fn a_folders_size_is_the_blocks_of_everything_in_it() {
        let tree = Tree::new("size");
        tree.file("a.bin", 300);
        tree.file("sub/b.bin", 10);
        tree.file("sub/deep/c.bin", 5);
        fs::create_dir(tree.0.join("empty")).unwrap();
        std::os::unix::fs::symlink(tree.0.join("sub"), tree.0.join("link")).unwrap();
        let scan = tree.scan(keep_all());
        let (bytes, items) = on_disk(&tree.0);
        assert_eq!((scan.root.size, scan.root.items), (bytes, items));
        assert_eq!(items, 7, "3 files, sub, deep, empty and the link");
        assert_eq!(scan.entries, items + 1);
        assert_eq!(scan.root.name, tree.0.to_str().unwrap());
        let a = tree.0.join("a.bin");
        assert_eq!(own(&a), fs::symlink_metadata(&a).unwrap().blocks() * 512);
        let link = scan.root.children.iter().find(|c| c.name == "link").unwrap();
        assert_eq!((link.kind, link.items, link.children.len()), (Kind::Link, 0, 0), "a link isn't followed");
    }

    #[test]
    fn entries_under_the_floor_fold_into_smaller() {
        let tree = Tree::new("floor");
        tree.file("big.bin", 300);
        tree.file("small.bin", 8);
        tree.file("tiny/inner.bin", 4);
        let scan = tree.scan(Options { min_bytes: 100 * 1024, ..Options::default() });
        assert_eq!(scan.floor, 100 * 1024);
        let names: Vec<_> = scan.root.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["big.bin"]);
        // small.bin, tiny and the file in it.
        let smaller = scan.root.smaller.unwrap();
        assert_eq!(smaller.items, 3);
        assert!(smaller.size >= 12 * 1024);
        assert_eq!(scan.root.items, 4);
    }

    #[test]
    fn depth_one_keeps_the_roots_entries_and_folds_what_is_under_them() {
        let tree = Tree::new("depth");
        tree.file("top.bin", 200);
        tree.file("one/inner.bin", 200);
        tree.file("one/two/deeper.bin", 200);
        let scan = tree.scan(Options { depth: 1, ..keep_all() });
        assert_eq!(scan.root.children.len(), 2);
        let one = scan.root.children.iter().find(|c| c.name == "one").unwrap();
        assert!(one.children.is_empty());
        let smaller = one.smaller.unwrap();
        assert_eq!((smaller.items, one.items), (3, 3), "inner.bin, two and deeper.bin");
        assert_eq!(one.size, own(&tree.0.join("one")) + smaller.size);
        assert!(scan.root.smaller.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_with_two_hard_links_counts_once() {
        let tree = Tree::new("links");
        let first = tree.file("one.bin", 200);
        fs::hard_link(&first, tree.0.join("two.bin")).unwrap();
        let scan = tree.scan(keep_all());
        let file = own(&first);
        assert!(file >= 200 * 1024);
        assert_eq!(scan.root.size, own(&tree.0) + file);
        let mut sizes: Vec<u64> = scan.root.children.iter().map(|c| c.size).collect();
        sizes.sort_unstable();
        assert_eq!(sizes, [0, file], "the second link takes nothing but is still an item");
        assert_eq!(scan.root.items, 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cant_be_opened_is_restricted() {
        use std::os::unix::fs::PermissionsExt;
        let tree = Tree::new("restricted");
        tree.file("open/a.bin", 8);
        tree.file("locked/b.bin", 8);
        let locked = tree.0.join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        // Root, and file systems that ignore modes, can still read it.
        let readable = fs::read_dir(&locked).is_ok();
        // A floor nothing reaches: a restricted folder is kept anyway.
        let scan = tree.scan(Options { min_bytes: 1 << 40, ..Options::default() });
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        if readable {
            return;
        }
        assert_eq!(scan.restricted, 1);
        let names: Vec<_> = scan.root.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["locked"]);
        let entry = &scan.root.children[0];
        assert!(entry.restricted);
        assert_eq!((entry.items, entry.size), (0, own(&locked)));
        assert_eq!(scan.root.items, 3, "open, a.bin and locked: what is in locked is unknown");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_given_as_the_root_scans_the_folder_it_points_to() {
        let tree = Tree::new("link-root");
        tree.file("real/a.bin", 200);
        let link = tree.0.join("link");
        std::os::unix::fs::symlink(tree.0.join("real"), &link).unwrap();
        let scan = scan(link.to_str().unwrap(), keep_all(), &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(scan.root.kind, Kind::Dir);
        assert_eq!(scan.root.name, dunce::canonicalize(tree.0.join("real")).unwrap().to_str().unwrap());
        assert_eq!(scan.root.children.len(), 1);
    }

    /// `link/..` is the folder above where the link points, not the folder the link sits in, as it reads.
    #[cfg(unix)]
    #[test]
    fn the_root_is_named_by_its_real_path_after_links_and_dot_dot() {
        let tree = Tree::new("real-path");
        tree.file("real/inner/a.bin", 8);
        tree.file("real/b.bin", 8);
        std::os::unix::fs::symlink(tree.0.join("real/inner"), tree.0.join("link")).unwrap();
        let path = format!("{}/link/..", tree.0.display());
        let scan = scan(&path, keep_all(), &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(scan.root.name, dunce::canonicalize(tree.0.join("real")).unwrap().to_str().unwrap());
        let mut names: Vec<_> = scan.root.children.iter().map(|c| c.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["b.bin", "inner"]);
    }

    #[test]
    fn a_path_under_the_home_folder_stays_there_with_more_slashes() {
        let home = dirs::home_dir().unwrap();
        assert_eq!(expand("~//a/b").unwrap(), home.join("a").join("b"));
        #[cfg(windows)]
        for share in [r"~/\\server\share", r"~//\server/share", r"~/\server\share"] {
            assert_eq!(expand(share).unwrap(), home.join("server").join("share"), "{share}");
        }
    }

    #[test]
    fn a_stopped_scan_is_an_error() {
        let tree = Tree::new("cancel");
        tree.file("a.bin", 4);
        let stopped = AtomicBool::new(true);
        let result = scan(tree.0.to_str().unwrap(), Options::default(), &stopped, |_| {});
        assert_eq!(result.unwrap_err(), "The scan was stopped");
    }

    fn find_in(tree: &Tree, names: &[&str], skip: &[&str], cap: usize) -> Found {
        let strings = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        search(tree.0.to_str().unwrap(), &strings(names), &strings(skip), cap, &AtomicBool::new(false), |_| {}).unwrap()
    }

    #[test]
    fn find_returns_what_is_named_and_doesnt_open_a_match_or_a_skipped_folder() {
        let tree = Tree::new("find");
        tree.file("a/.git/HEAD", 0);
        tree.file("a/.git/modules/inner/.git/HEAD", 0);
        tree.file("a/src/main.rs", 1);
        // A worktree's `.git` is a file.
        tree.file("b/linked/.git", 0);
        tree.file("b/notes/marker.txt", 0);
        tree.file("c/deep/er/.git/HEAD", 0);
        tree.file("c/node_modules/pkg/.git/HEAD", 0);
        tree.file("c/.Trash/old/.git/HEAD", 0);
        #[cfg(unix)]
        std::os::unix::fs::symlink(tree.0.join("c"), tree.0.join("b/to-c")).unwrap();
        let at = |rest: &str| rest.split('/').fold(tree.0.clone(), |path, part| path.join(part)).to_str().unwrap().to_string();

        let found = find_in(&tree, &[".git"], &["node_modules", ".Trash"], MAX_FOUND);
        assert_eq!(found.paths, [at("a/.git"), at("b/linked/.git"), at("c/deep/er/.git")], "not the .git inside a .git, a skipped name or a link");
        // The root and what is listed in the folders it opened: a match or a skipped folder counts, what is in it doesn't.
        assert_eq!(found.restricted, 0);
        assert_eq!(found.entries, if cfg!(unix) { 17 } else { 16 });

        let unskipped = find_in(&tree, &[".git"], &[], MAX_FOUND);
        assert_eq!(unskipped.paths.len(), 5);
        assert!(unskipped.paths.contains(&at("c/node_modules/pkg/.git")) && unskipped.paths.contains(&at("c/.Trash/old/.git")));

        // Several names, a file among them.
        let both = find_in(&tree, &[".git", "marker.txt"], &["node_modules", ".Trash"], MAX_FOUND);
        assert_eq!(both.paths.len(), 4);
        assert!(both.paths.contains(&at("b/notes/marker.txt")));
    }

    #[test]
    fn find_stops_at_the_cap_and_when_stopped() {
        let tree = Tree::new("find-cap");
        for n in 0..5 {
            tree.file(&format!("r{n}/.git/HEAD"), 0);
        }
        let capped = find_in(&tree, &[".git"], &[], 3);
        assert_eq!(capped.paths.len(), 3);
        assert!(capped.paths.windows(2).all(|w| w[0] < w[1]), "sorted");
        assert_eq!(find_in(&tree, &[".git"], &[], 5).paths.len(), 5);

        let stopped = AtomicBool::new(true);
        let result = find(tree.0.to_str().unwrap(), &[".git".into()], &[], &stopped, |_| {});
        assert_eq!(result.unwrap_err(), "The scan was stopped");
    }

    #[test]
    fn over_the_budget_the_floor_rises_and_the_biggest_stay() {
        let tree = Tree::new("budget");
        for (name, kib) in [("a.bin", 400), ("b.bin", 300), ("c.bin", 200), ("d.bin", 100)] {
            tree.file(name, kib);
        }
        let scan = tree.scan(Options { max_entries: 2, ..keep_all() });
        let names: Vec<_> = scan.root.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["a.bin", "b.bin"]);
        let (c, d) = (own(&tree.0.join("c.bin")), own(&tree.0.join("d.bin")));
        assert_eq!(scan.floor, c + 1, "just above the biggest entry that didn't fit");
        let smaller = scan.root.smaller.unwrap();
        assert_eq!((smaller.items, smaller.size), (2, c + d));
        assert_eq!(scan.root.items, 4);
    }

    #[test]
    fn the_volumes_macos_keeps_inside_system_are_not_disks() {
        assert!(is_internal(Path::new("/System/Volumes/Data")));
        assert!(is_internal(Path::new("/System/Volumes/VM")));
        for mount in ["/", "/Volumes/Backup", "/System", "/System/Library", "/SystemVolumes/Data", "/Users/me/System/Volumes/Data"] {
            assert!(!is_internal(Path::new(mount)), "{mount}");
        }
    }

    /// A walk of `/System` would reach the whole disk through `/System/Volumes/Data`, as a walk of `/` would.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_walk_of_system_or_above_it_skips_the_volumes_inside_it() {
        let volumes = Some(PathBuf::from("/System/Volumes"));
        assert_eq!(skipped(Path::new("/")), volumes);
        assert_eq!(skipped(Path::new("/System")), volumes);
        assert_eq!(skipped(Path::new("/System/")), volumes);
        for root in ["/System/Volumes", "/System/Volumes/Data", "/System/Library", "/Users", "/Systems"] {
            assert_eq!(skipped(Path::new(root)), None, "{root}");
        }
    }

    fn child<'e>(entry: &'e Entry, name: &str) -> Option<&'e Entry> {
        entry.children.iter().find(|c| c.name == name)
    }

    fn reuse(path: &Path, options: Options) -> Scan {
        scan(path.to_str().unwrap(), Options { reuse: true, ..options }, &AtomicBool::new(false), |_| {}).unwrap()
    }

    #[test]
    fn a_scan_with_reuse_answers_from_the_walk_that_holds_the_folder() {
        let tree = Tree::new("reuse");
        tree.file("sub/big.bin", 300);
        tree.file("sub/deep/more.bin", 200);
        let first = tree.scan(keep_all());
        let sub = tree.0.join("sub");
        tree.file("sub/later.bin", 100);

        let reused = reuse(&sub, keep_all());
        let before = child(&first.root, "sub").unwrap();
        assert_eq!((reused.root.size, reused.root.items), (before.size, before.items), "as the first walk found it");
        assert!(child(&reused.root, "later.bin").is_none());
        assert_eq!(reused.root.name, sub.to_str().unwrap());

        let walked = tree.scan_at(&sub, keep_all());
        assert!(child(&walked.root, "later.bin").is_some(), "without reuse it walks");
    }

    #[test]
    fn a_scan_with_reuse_leaves_out_what_is_gone_since() {
        let tree = Tree::new("reuse-gone");
        let big = tree.file("sub/big.bin", 300);
        tree.file("sub/deep/more.bin", 200);
        tree.file("sub/keep.bin", 100);
        let first = tree.scan(keep_all());
        let before = child(&first.root, "sub").unwrap();
        let deep = child(before, "deep").unwrap();
        let (big_size, deep_size, deep_items) = (own(&big), deep.size, deep.items);
        fs::remove_file(&big).unwrap();
        fs::remove_dir_all(tree.0.join("sub/deep")).unwrap();

        let reused = reuse(&tree.0.join("sub"), keep_all());
        let names: Vec<_> = reused.root.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["keep.bin"]);
        assert_eq!(reused.root.size, before.size - big_size - deep_size);
        assert_eq!(reused.root.items, before.items - 1 - (deep_items + 1));
    }

    #[test]
    fn a_scan_with_reuse_walks_when_the_kept_walk_is_too_coarse() {
        let tree = Tree::new("reuse-coarse");
        tree.file("sub/big.bin", 300);
        // Kept down to 64 KiB, coarser than 4 times 4 KiB.
        let first = tree.scan(Options { min_bytes: 100 * 1024, ..Options::default() });
        assert_eq!(first.floor, 100 * 1024);
        tree.file("sub/later.bin", 8);
        let fine = reuse(&tree.0.join("sub"), Options { min_bytes: 4096, ..Options::default() });
        assert!(child(&fine.root, "later.bin").is_some());
        assert_eq!(fine.floor, 4096);
    }

    #[test]
    fn listing_a_folder_with_reuse_doesnt_walk_the_folders_a_kept_walk_sized() {
        let tree = Tree::new("reuse-list");
        tree.file("sub/big.bin", 300);
        tree.file("other/big.bin", 200);
        let first = tree.scan(Options { min_bytes: 100 * 1024, ..Options::default() });
        let sized = child(&first.root, "sub").unwrap().size;
        tree.file("sub/later.bin", 300);
        tree.file("small/new.bin", 8);
        tree.file("top.txt", 1);

        let listed = reuse(&tree.0, Options { min_bytes: 0, depth: 1, ..Options::default() });
        let sub = child(&listed.root, "sub").unwrap();
        assert_eq!(sub.size, sized, "sized by the kept walk");
        assert!(sub.children.is_empty() && sub.smaller.unwrap().items == 1);
        assert!(child(&listed.root, "top.txt").is_some() && child(&listed.root, "small").is_some(), "what is new in the folder shows");

        let walked = tree.scan_at(&tree.0, Options { min_bytes: 0, depth: 1, ..Options::default() });
        assert!(child(&walked.root, "sub").unwrap().size > sized);
    }

    /// `cp -c` makes an APFS clone: both files report their full blocks, but they share them.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_clone_counts_its_shared_blocks_once() {
        let tree = Tree::new("clone");
        let first = tree.file("one.bin", 512);
        let status = std::process::Command::new("cp").arg("-c").arg(&first).arg(tree.0.join("two.bin")).status().unwrap();
        assert!(status.success());
        let scan = tree.scan(keep_all());
        let file = own(&first);
        assert_eq!(own(&tree.0.join("two.bin")), file, "each clone reports all its blocks");
        assert_eq!(scan.root.size, own(&tree.0) + file, "the shared blocks count once");
        assert_eq!(scan.root.items, 2);
    }
}
