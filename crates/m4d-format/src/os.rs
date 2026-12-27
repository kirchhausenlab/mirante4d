use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use sysinfo::{MemoryRefreshKind, RefreshKind, System};
use tempfile::NamedTempFile;

pub fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.read_exact_at(buf, offset)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut total = 0usize;
        while total < buf.len() {
            let n = file.seek_read(&mut buf[total..], offset + total as u64)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "unexpected end of file",
                ));
            }
            total += n;
        }
        Ok(())
    }
}

pub fn write_all_at(file: &File, buf: &[u8], offset: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.write_all_at(buf, offset)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut total = 0usize;
        while total < buf.len() {
            let n = file.seek_write(&buf[total..], offset + total as u64)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "failed to write whole buffer",
                ));
            }
            total += n;
        }
        Ok(())
    }
}

pub fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

pub fn sync_parent_dir(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    sync_dir(parent)
}

pub fn write_file_atomic(destination: &Path, bytes: &[u8], overwrite: bool) -> io::Result<()> {
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temp = NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    if overwrite {
        temp.persist(destination).map_err(|e| e.error)?;
    } else {
        temp.persist_noclobber(destination).map_err(|e| e.error)?;
    }
    sync_parent_dir(destination)
}

pub fn open_exclusive_lock(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    file.try_lock().map_err(|err| match err {
        fs::TryLockError::WouldBlock => io::Error::new(io::ErrorKind::WouldBlock, "file is locked"),
        fs::TryLockError::Error(io_err) => io_err,
    })?;
    Ok(file)
}

pub fn open_existing_exclusive_lock(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(false)
        .open(path)?;
    file.try_lock().map_err(|err| match err {
        fs::TryLockError::WouldBlock => io::Error::new(io::ErrorKind::WouldBlock, "file is locked"),
        fs::TryLockError::Error(io_err) => io_err,
    })?;
    Ok(file)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryInfo {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

pub fn system_memory() -> MemoryInfo {
    let mut sys = match System::new_with_specifics(
        RefreshKind::nothing().with_memory(MemoryRefreshKind::everything()),
    ) {
        Ok(s) => s,
        Err(_) => {
            return MemoryInfo {
                total_bytes: 4 * 1024 * 1024 * 1024,
                available_bytes: 2 * 1024 * 1024 * 1024,
            };
        }
    };
    sys.refresh_memory();
    let total_bytes = sys.total_memory();
    let available_bytes = sys.available_memory();
    #[cfg(target_os = "linux")]
    let (total_bytes, available_bytes) = if let Some(cg) = linux_cgroup_memory_limits() {
        (
            total_bytes.min(cg.limit_bytes),
            available_bytes.min(cg.available_bytes),
        )
    } else {
        (total_bytes, available_bytes)
    };
    MemoryInfo {
        total_bytes,
        available_bytes: available_bytes.min(total_bytes),
    }
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CgroupMemoryLimits {
    pub limit_bytes: u64,
    pub available_bytes: u64,
}

#[cfg(target_os = "linux")]
pub(crate) fn linux_cgroup_memory_limits() -> Option<CgroupMemoryLimits> {
    let cgroup_text = fs::read_to_string("/proc/self/cgroup").ok()?;
    let mount_text = fs::read_to_string("/proc/self/mountinfo").ok()?;
    let mut best: Option<CgroupMemoryLimits> = None;

    for line in cgroup_text.lines() {
        let mut parts = line.splitn(3, ':');
        let id = parts.next()?;
        let controllers = parts.next()?;
        let rel_path = parts.next()?;

        let found = if id == "0" && controllers.is_empty() {
            find_cgroup_mount(&mount_text, "cgroup2", None)
                .and_then(|root| walk_cgroup_v2(&root, rel_path))
        } else if controllers.split(',').any(|c| c == "memory") {
            find_cgroup_mount(&mount_text, "cgroup", Some("memory"))
                .and_then(|root| walk_cgroup_v1(&root, rel_path))
        } else {
            None
        };
        if let Some(lim) = found {
            best = Some(match best {
                None => lim,
                Some(prev) => CgroupMemoryLimits {
                    limit_bytes: prev.limit_bytes.min(lim.limit_bytes),
                    available_bytes: prev.available_bytes.min(lim.available_bytes),
                },
            });
        }
    }
    best.map(|lim| CgroupMemoryLimits {
        limit_bytes: lim.limit_bytes,
        available_bytes: lim.available_bytes.min(lim.limit_bytes),
    })
}

#[cfg(target_os = "linux")]
fn find_cgroup_mount(mountinfo: &str, fs_type: &str, controller: Option<&str>) -> Option<PathBuf> {
    for line in mountinfo.lines() {
        let (left, right) = line.split_once(" - ")?;
        let right_fields: Vec<&str> = right.split_whitespace().collect();
        if right_fields.first().copied() != Some(fs_type) {
            continue;
        }
        if let Some(ctrl) = controller {
            let opts = right_fields.get(2).copied().unwrap_or("");
            if !opts.split(',').any(|o| o == ctrl) {
                continue;
            }
        }
        let left_fields: Vec<&str> = left.split_whitespace().collect();
        if let Some(mount_point) = left_fields.get(4) {
            return Some(PathBuf::from(unescape_mount_path(mount_point)));
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn unescape_mount_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() {
            let d0 = bytes[i + 1];
            let d1 = bytes[i + 2];
            let d2 = bytes[i + 3];
            if (b'0'..=b'7').contains(&d0)
                && (b'0'..=b'7').contains(&d1)
                && (b'0'..=b'7').contains(&d2)
            {
                let val = ((d0 - b'0') << 6) | ((d1 - b'0') << 3) | (d2 - b'0');
                out.push(val);
                i += 4;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(target_os = "linux")]
fn walk_cgroup_v2(root: &Path, rel_path: &str) -> Option<CgroupMemoryLimits> {
    let mut best: Option<CgroupMemoryLimits> = None;
    let mut current = root.to_path_buf();
    let trimmed = rel_path.trim_start_matches('/');
    let mut ancestors = vec![current.clone()];
    if !trimmed.is_empty() {
        for part in trimmed.split('/') {
            current.push(part);
            ancestors.push(current.clone());
        }
    }
    for dir in ancestors {
        if let Some(limit) = read_cgroup_limit(&dir.join("memory.max")) {
            let remaining = read_u64_file(&dir.join("memory.current")).map(|used| {
                let inactive_file =
                    read_stat_key(&dir.join("memory.stat"), "inactive_file").unwrap_or(0);
                limit.saturating_sub(used.saturating_sub(inactive_file))
            });
            best = Some(match best {
                None => CgroupMemoryLimits {
                    limit_bytes: limit,
                    available_bytes: remaining.unwrap_or(limit),
                },
                Some(prev) => CgroupMemoryLimits {
                    limit_bytes: prev.limit_bytes.min(limit),
                    available_bytes: remaining
                        .map_or(prev.available_bytes, |r| prev.available_bytes.min(r)),
                },
            });
        }
    }
    best
}

#[cfg(target_os = "linux")]
fn walk_cgroup_v1(root: &Path, rel_path: &str) -> Option<CgroupMemoryLimits> {
    let mut best: Option<CgroupMemoryLimits> = None;
    let mut current = root.to_path_buf();
    let trimmed = rel_path.trim_start_matches('/');
    let mut ancestors = vec![current.clone()];
    if !trimmed.is_empty() {
        for part in trimmed.split('/') {
            current.push(part);
            ancestors.push(current.clone());
        }
    }
    for dir in ancestors {
        if let Some(limit) = read_u64_file(&dir.join("memory.limit_in_bytes"))
            && limit < (1u64 << 60)
        {
            let remaining = read_u64_file(&dir.join("memory.usage_in_bytes")).map(|used| {
                let inactive_file = read_stat_key(&dir.join("memory.stat"), "total_inactive_file")
                    .or_else(|| read_stat_key(&dir.join("memory.stat"), "inactive_file"))
                    .unwrap_or(0);
                limit.saturating_sub(used.saturating_sub(inactive_file))
            });
            best = Some(match best {
                None => CgroupMemoryLimits {
                    limit_bytes: limit,
                    available_bytes: remaining.unwrap_or(limit),
                },
                Some(prev) => CgroupMemoryLimits {
                    limit_bytes: prev.limit_bytes.min(limit),
                    available_bytes: remaining
                        .map_or(prev.available_bytes, |r| prev.available_bytes.min(r)),
                },
            });
        }
    }
    best
}

#[cfg(target_os = "linux")]
fn read_cgroup_limit(path: &Path) -> Option<u64> {
    let text = fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    if trimmed == "max" {
        return None;
    }
    trimmed.parse::<u64>().ok()
}

#[cfg(target_os = "linux")]
fn read_u64_file(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse::<u64>().ok()
}

#[cfg(target_os = "linux")]
fn read_stat_key(path: &Path, key: &str) -> Option<u64> {
    let text = fs::read_to_string(path).ok()?;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() == Some(key) {
            return parts.next()?.parse::<u64>().ok();
        }
    }
    None
}

pub fn is_ram_or_network_fs(path: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        if let Some(fs_type) = linux_mount_fs_type(path) {
            return matches!(
                fs_type.as_str(),
                "tmpfs" | "ramfs" | "nfs" | "nfs4" | "cifs" | "smb3" | "fuse.sshfs"
            );
        }
        false
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        false
    }
}

#[cfg(target_os = "linux")]
fn linux_mount_fs_type(path: &Path) -> Option<String> {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mountinfo = fs::read_to_string("/proc/self/mountinfo").ok()?;
    let mut best_len = 0usize;
    let mut best_fs: Option<String> = None;
    for line in mountinfo.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let left_fields: Vec<&str> = left.split_whitespace().collect();
        let right_fields: Vec<&str> = right.split_whitespace().collect();
        let Some(mount_raw) = left_fields.get(4) else {
            continue;
        };
        let Some(fs_type) = right_fields.first() else {
            continue;
        };
        let mount_path = PathBuf::from(unescape_mount_path(mount_raw));
        if canonical.starts_with(&mount_path) {
            let len = mount_path.as_os_str().len();
            if len >= best_len {
                best_len = len;
                best_fs = Some((*fs_type).to_string());
            }
        }
    }
    best_fs
}

pub fn local_disk_scratch_root() -> io::Result<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(explicit) = std::env::var("MIRANTE4D_SCRATCH_DIR")
        && !explicit.is_empty()
    {
        candidates.push(PathBuf::from(explicit));
    }
    #[cfg(target_os = "linux")]
    {
        candidates.push(PathBuf::from("/var/tmp").join("mirante4d"));
    }
    if let Some(cache) = dirs::cache_dir() {
        candidates.push(cache.join("mirante4d").join("scratch"));
    }
    candidates.push(std::env::temp_dir().join("mirante4d"));

    for candidate in &candidates {
        let probe = existing_ancestor(candidate);
        if !is_ram_or_network_fs(&probe) && fs::create_dir_all(candidate).is_ok() {
            return Ok(candidate.clone());
        }
    }
    let fallback = candidates
        .into_iter()
        .last()
        .unwrap_or_else(|| std::env::temp_dir().join("mirante4d"));
    fs::create_dir_all(&fallback)?;
    Ok(fallback)
}

fn existing_ancestor(path: &Path) -> PathBuf {
    let mut current = if path.is_absolute() {
        path.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(path),
            Err(_) => path.to_path_buf(),
        }
    };
    while !current.exists() {
        if !current.pop() || current.as_os_str().is_empty() {
            return std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        }
    }
    current
}
