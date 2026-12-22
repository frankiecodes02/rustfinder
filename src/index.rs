//! The file index: every file name on the machine, held in a few flat arrays so
//! that a search is a linear scan over contiguous memory.

use std::{
    fs, io,
    io::Write,
    path::{MAIN_SEPARATOR, Path, PathBuf},
};

use rayon::prelude::*;

const MAGIC: &[u8; 8] = b"QFINDEX1";
pub const NO_PARENT: u32 = u32::MAX;

/// Folders full of generated files. They stay searchable but rank lower.
const NOISY: &[&str] = &[
    "node_modules", ".git", ".cache", "cache", "__pycache__", "target", "winsxs", "servicing",
    "$recycle.bin", "temp", "tmp", "trash", ".cargo", ".rustup", ".npm", "site-packages",
    "driverstore", "installer", "assembly", "packages",
];

/// Strings stored back to back, each followed by a NUL so that a substring scan
/// over the whole buffer cannot match across two names.
#[derive(Default, PartialEq, Debug)]
pub struct Names {
    text: String,
    starts: Vec<u32>,
}

impl Names {
    fn push(&mut self, name: &str) -> io::Result<()> {
        let start = u32::try_from(self.text.len())
            .map_err(|_| io::Error::other("index exceeds 4 GiB of names"))?;
        self.starts.push(start);
        self.text.push_str(name);
        self.text.push('\0');
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.starts.len()
    }

    /// Byte offset of name `i`; `start(len())` is the end of the buffer.
    pub fn start(&self, i: usize) -> usize {
        self.starts.get(i).map_or(self.text.len(), |&s| s as usize)
    }

    pub fn get(&self, i: usize) -> &str {
        &self.text[self.start(i)..self.start(i + 1) - 1]
    }

    pub fn bytes(&self) -> &[u8] {
        self.text.as_bytes()
    }

    /// Rebuild from the raw buffer; the offsets are implied by the NULs.
    fn from_text(text: String) -> Option<Self> {
        if !text.is_empty() && !text.ends_with('\0') {
            return None;
        }
        let mut starts = Vec::with_capacity(text.len() / 16);
        let mut next = 0;
        for end in memchr::memchr_iter(0, text.as_bytes()) {
            starts.push(u32::try_from(next).ok()?);
            next = end + 1;
        }
        Some(Self { text, starts })
    }
}

#[derive(Default)]
pub struct Index {
    pub files: Names,
    pub files_lower: Names,
    /// Folder id of each file.
    pub file_dir: Vec<u32>,
    pub dirs: Names,
    pub dirs_lower: Names,
    /// Parent folder id of each folder. Always smaller than the folder's own id.
    pub dir_parent: Vec<u32>,
    /// Ranking penalty of each folder, derived from depth and noise.
    pub dir_penalty: Vec<i32>,
    /// Folders that could not be read, usually for lack of permission.
    pub unreadable: usize,
}

struct Listing {
    dirs: Vec<(String, PathBuf)>,
    files: Vec<(String, String)>,
}

fn list_dir(path: &Path) -> io::Result<Listing> {
    let mut out = Listing { dirs: Vec::new(), files: Vec::new() };
    for entry in fs::read_dir(path)? {
        let Ok(entry) = entry else { continue };
        let Ok(kind) = entry.file_type() else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        // Links report neither is_dir nor a loop: they are listed, never followed.
        if kind.is_dir() {
            out.dirs.push((name, entry.path()));
        } else {
            let lower = name.to_lowercase();
            out.files.push((name, lower));
        }
    }
    Ok(out)
}

impl Index {
    /// Walk `roots`, level by level, listing the folders of a level in parallel.
    pub fn build(roots: &[PathBuf], skip: &[PathBuf]) -> io::Result<Self> {
        let mut index = Self::default();
        let mut level: Vec<(u32, PathBuf)> = Vec::new();
        for root in roots {
            let id = index.push_dir(&root.to_string_lossy(), NO_PARENT)?;
            level.push((id, root.clone()));
        }
        while !level.is_empty() {
            let listings: Vec<_> =
                level.par_iter().map(|(id, path)| (*id, list_dir(path))).collect();
            level.clear();
            for (id, listing) in listings {
                let Ok(listing) = listing else {
                    index.unreadable += 1;
                    continue;
                };
                for (name, lower) in listing.files {
                    index.files.push(&name)?;
                    index.files_lower.push(&lower)?;
                    index.file_dir.push(id);
                }
                for (name, path) in listing.dirs {
                    if !skip.contains(&path) {
                        level.push((index.push_dir(&name, id)?, path));
                    }
                }
            }
        }
        index.score_dirs();
        Ok(index)
    }

    fn push_dir(&mut self, name: &str, parent: u32) -> io::Result<u32> {
        let id = self.dir_parent.len() as u32;
        self.dirs.push(name)?;
        self.dirs_lower.push(&name.to_lowercase())?;
        self.dir_parent.push(parent);
        Ok(id)
    }

    fn score_dirs(&mut self) {
        let mut noisy = Vec::with_capacity(self.dir_parent.len());
        self.dir_penalty = Vec::with_capacity(self.dir_parent.len());
        for (i, &parent) in self.dir_parent.iter().enumerate() {
            let own = NOISY.contains(&self.dirs_lower.get(i));
            let (base, inherited) = match parent {
                NO_PARENT => (0, false),
                p => (self.dir_penalty[p as usize] + 2, noisy[p as usize]),
            };
            // Only the first noisy folder on the way down counts.
            self.dir_penalty.push(base + if own && !inherited { 50 } else { 0 });
            noisy.push(own || inherited);
        }
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn dir_path(&self, dir: u32) -> String {
        let mut chain = Vec::new();
        let mut at = dir;
        while at != NO_PARENT {
            chain.push(self.dirs.get(at as usize));
            at = self.dir_parent[at as usize];
        }
        let mut path = String::new();
        for part in chain.into_iter().rev() {
            if !path.is_empty() && !path.ends_with(MAIN_SEPARATOR) {
                path.push(MAIN_SEPARATOR);
            }
            path.push_str(part);
        }
        path
    }

    /// Write to a temporary file first, so a reader never sees half an index.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let tmp = path.with_extension("tmp");
        let mut out = io::BufWriter::with_capacity(1 << 20, fs::File::create(&tmp)?);
        out.write_all(MAGIC)?;
        for names in [&self.files, &self.files_lower, &self.dirs, &self.dirs_lower] {
            out.write_all(&(names.text.len() as u64).to_le_bytes())?;
            out.write_all(names.bytes())?;
        }
        for ids in [&self.file_dir, &self.dir_parent] {
            out.write_all(&(ids.len() as u64).to_le_bytes())?;
            for id in ids {
                out.write_all(&id.to_le_bytes())?;
            }
        }
        out.into_inner().map_err(|e| e.into_error())?;
        fs::rename(tmp, path)
    }

    /// `None` if the cache is missing, damaged, or from another version.
    pub fn load(path: &Path) -> Option<Self> {
        let data = fs::read(path).ok()?;
        let mut rest = data.strip_prefix(MAGIC)?;
        let mut names = || Names::from_text(String::from_utf8(take(&mut rest, 1)?.to_vec()).ok()?);
        let (files, files_lower, dirs, dirs_lower) = (names()?, names()?, names()?, names()?);
        let mut ids = || -> Option<Vec<u32>> {
            let raw = take(&mut rest, 4)?;
            Some(raw.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect())
        };
        let (file_dir, dir_parent) = (ids()?, ids()?);
        let valid = files.len() == files_lower.len()
            && files.len() == file_dir.len()
            && dirs.len() == dirs_lower.len()
            && dirs.len() == dir_parent.len()
            && file_dir.iter().all(|&d| (d as usize) < dirs.len())
            && dir_parent.iter().enumerate().all(|(i, &p)| p == NO_PARENT || (p as usize) < i);
        if !valid {
            return None;
        }
        let mut index =
            Self { files, files_lower, file_dir, dirs, dirs_lower, dir_parent, ..Self::default() };
        index.score_dirs();
        Some(index)
    }
}

/// Split a length-prefixed block of `size`-byte items off the front of `rest`.
fn take<'a>(rest: &mut &'a [u8], size: usize) -> Option<&'a [u8]> {
    let (len, tail) = rest.split_first_chunk::<8>()?;
    let len = usize::try_from(u64::from_le_bytes(*len)).ok()?.checked_mul(size)?;
    let (block, tail) = tail.split_at_checked(len)?;
    *rest = tail;
    Some(block)
}

/// Every local drive. Network and optical drives are left out.
#[cfg(windows)]
pub fn roots() -> (Vec<PathBuf>, Vec<PathBuf>) {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    const REMOVABLE: u32 = 2;
    const FIXED: u32 = 3;
    const RAMDISK: u32 = 6;
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    let roots = (0..26u8)
        .filter(|bit| mask & (1 << bit) != 0)
        .map(|bit| format!("{}:\\", (b'A' + bit) as char))
        .filter(|root| {
            let wide: Vec<u16> = root.encode_utf16().chain([0]).collect();
            // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call.
            matches!(unsafe { GetDriveTypeW(wide.as_ptr()) }, REMOVABLE | FIXED | RAMDISK)
        })
        .map(PathBuf::from)
        .collect();
    (roots, Vec::new())
}

/// The whole tree, minus kernel pseudo-filesystems and network mounts.
#[cfg(not(windows))]
pub fn roots() -> (Vec<PathBuf>, Vec<PathBuf>) {
    const SKIP_TYPES: &[&str] = &[
        "proc", "sysfs", "devtmpfs", "devpts", "cgroup2", "cgroup", "debugfs", "tracefs",
        "securityfs", "efivarfs", "bpf", "pstore", "configfs", "fusectl", "mqueue", "hugetlbfs",
        "autofs", "binfmt_misc", "nfs", "nfs4", "cifs", "smb3", "overlay", "nsfs",
    ];
    let mounts = fs::read_to_string("/proc/mounts").unwrap_or_default();
    let mut skip: Vec<PathBuf> = ["/proc", "/sys", "/dev", "/run"].map(PathBuf::from).into();
    for line in mounts.lines() {
        let mut fields = line.split(' ').skip(1);
        if let (Some(at), Some(kind)) = (fields.next(), fields.next())
            && at != "/"
            && (SKIP_TYPES.contains(&kind) || kind.starts_with("fuse."))
        {
            skip.push(at.replace("\\040", " ").into());
        }
    }
    (vec!["/".into()], skip)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A scratch folder that is removed when dropped.
    pub struct Tree(pub PathBuf);

    impl Tree {
        pub fn new(name: &str, files: &[&str]) -> Self {
            let root = std::env::temp_dir().join(format!("rustfinder-{name}-{}", std::process::id()));
            for file in files {
                let path = root.join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, "").unwrap();
            }
            Self(root)
        }

        pub fn index(&self) -> Index {
            Index::build(std::slice::from_ref(&self.0), &[]).unwrap()
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_every_file_with_its_real_path() {
        let tree = Tree::new("walk", &["a.txt", "b/c/Räksmörgås.TXT", "b/d.txt"]);
        let index = tree.index();
        assert_eq!(index.len(), 3);
        for i in 0..index.len() {
            let path = Path::new(&index.dir_path(index.file_dir[i])).join(index.files.get(i));
            assert!(path.is_file(), "{path:?}");
        }
    }

    #[test]
    fn skips_excluded_folders() {
        let tree = Tree::new("skip", &["keep/a", "skip/b"]);
        let index = Index::build(std::slice::from_ref(&tree.0), &[tree.0.join("skip")]).unwrap();
        assert_eq!(index.len(), 1);
    }

    #[test]
    fn cache_round_trips_and_rejects_damage() {
        let tree = Tree::new("cache", &["x/one", "x/y/two"]);
        let index = tree.index();
        let file = tree.0.join("index.bin");
        index.save(&file).unwrap();
        let loaded = Index::load(&file).unwrap();
        assert_eq!(loaded.files, index.files);
        assert_eq!(loaded.file_dir, index.file_dir);
        assert_eq!(loaded.dir_penalty, index.dir_penalty);
        assert_eq!(loaded.dir_path(2), index.dir_path(2));

        let good = fs::read(&file).unwrap();
        for cut in 0..good.len() {
            fs::write(&file, &good[..cut]).unwrap();
            assert!(Index::load(&file).is_none(), "accepted a cache cut at {cut}");
        }
    }
}
