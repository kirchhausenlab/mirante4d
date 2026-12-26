use crate::error::FormatError;
use crate::os::{
    local_disk_scratch_root, open_exclusive_lock, open_existing_exclusive_lock, sync_dir,
    sync_parent_dir,
};
use serde::Deserialize;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use uuid::Uuid;

const COPY_CHUNK_BYTES: usize = 256 * 1024;
const TEMP_PACKAGES_SUBDIR: &str = "temp-packages";
const TEMP_LOCK_FILE: &str = "temp.lock";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameOutcome {
    Renamed,
    CrossDevice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyOutcome {
    Copied,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyProgress {
    pub copied_bytes: u64,
    pub total_bytes: u64,
}

impl CopyProgress {
    pub fn fraction(self) -> f32 {
        if self.total_bytes == 0 {
            1.0
        } else {
            (self.copied_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
        }
    }
}

pub struct TempPackageGuard {
    wrapper_dir: PathBuf,
    package_dir: PathBuf,
    lock: Option<File>,
}

impl TempPackageGuard {
    pub fn create(
        scratch_root: Option<&Path>,
        package_name_hint: &str,
    ) -> Result<Self, FormatError> {
        let base = resolve_temp_packages_root(scratch_root)?;
        fs::create_dir_all(&base).map_err(|e| FormatError::io(&base, e))?;

        let wrapper_dir = base.join(Uuid::new_v4().to_string());
        fs::create_dir_all(&wrapper_dir).map_err(|e| FormatError::io(&wrapper_dir, e))?;

        let lock_path = wrapper_dir.join(TEMP_LOCK_FILE);
        let lock = match open_exclusive_lock(&lock_path) {
            Ok(lock) => lock,
            Err(err) => {
                let _ = fs::remove_dir_all(&wrapper_dir);
                return Err(FormatError::io(&lock_path, err));
            }
        };

        let safe_name = sanitize_package_file_name(package_name_hint);
        let package_dir = wrapper_dir.join(safe_name);
        Ok(Self {
            wrapper_dir,
            package_dir,
            lock: Some(lock),
        })
    }

    pub fn package_dir(&self) -> &Path {
        &self.package_dir
    }

    pub fn wrapper_dir(&self) -> &Path {
        &self.wrapper_dir
    }
}

impl Drop for TempPackageGuard {
    fn drop(&mut self) {
        if let Some(lock) = self.lock.take() {
            let _ = remove_locked_temp_dir(&self.wrapper_dir, lock);
        }
    }
}

#[derive(Deserialize)]
struct ManifestIdOnly {
    package_identifier: Uuid,
}

pub fn sweep_stale_temp_packages(scratch_root: Option<&Path>) -> Vec<Uuid> {
    let Ok(base) = resolve_temp_packages_root(scratch_root) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(&base) else {
        return Vec::new();
    };
    let mut swept_ids = Vec::new();
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let dir = entry.path();
        let lock_path = dir.join(TEMP_LOCK_FILE);
        let Ok(lock) = open_existing_exclusive_lock(&lock_path) else {
            continue;
        };
        collect_manifest_ids_in_dir(&dir, &mut swept_ids);
        let _ = remove_locked_temp_dir(&dir, lock);
    }
    swept_ids
}

pub fn validate_package_file_name(raw: &str) -> Result<String, FormatError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(FormatError::InvalidManifest(
            "package name cannot be empty".into(),
        ));
    }
    let stem = trimmed.strip_suffix(".m4d").unwrap_or(trimmed).trim();
    if stem.is_empty() || stem == "." || stem == ".." {
        return Err(FormatError::InvalidManifest(
            "package name must be a valid folder name".into(),
        ));
    }
    if stem.starts_with('.') || stem.ends_with('.') {
        return Err(FormatError::InvalidManifest(
            "package name cannot start or end with '.'".into(),
        ));
    }
    if stem.chars().any(is_illegal_filename_char) {
        return Err(FormatError::InvalidManifest(
            "package name contains unsupported path characters".into(),
        ));
    }
    if is_windows_reserved_name(stem) {
        return Err(FormatError::InvalidManifest(
            "package name uses a reserved system name".into(),
        ));
    }
    Ok(format!("{stem}.m4d"))
}

pub fn sanitize_package_file_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let stem_raw = trimmed.strip_suffix(".m4d").unwrap_or(trimmed);
    let cleaned: String = stem_raw
        .chars()
        .map(|c| if is_illegal_filename_char(c) { '_' } else { c })
        .collect();
    let stem = cleaned.trim_matches(|c: char| c.is_whitespace() || c == '.');
    if stem.is_empty() || stem == "." || stem == ".." || is_windows_reserved_name(stem) {
        "dataset.m4d".to_string()
    } else {
        format!("{stem}.m4d")
    }
}

pub fn try_rename_package_dir(
    src: &Path,
    dest: &Path,
    overwrite: bool,
) -> Result<RenameOutcome, FormatError> {
    validate_relocate_paths(src, dest)?;
    if !overwrite && fs::symlink_metadata(dest).is_ok() {
        return Err(FormatError::io(
            dest,
            io::Error::new(io::ErrorKind::AlreadyExists, "destination already exists"),
        ));
    }
    let dest_parent = parent_or_dot(dest);
    fs::create_dir_all(dest_parent).map_err(|e| FormatError::io(dest_parent, e))?;

    if are_different_devices(src, dest_parent) {
        return Ok(RenameOutcome::CrossDevice);
    }

    if overwrite && fs::symlink_metadata(dest).is_ok() {
        let backup = dest_parent.join(format!(".m4d-backup-{}", Uuid::new_v4()));
        fs::rename(dest, &backup).map_err(|e| FormatError::io(dest, e))?;
        match fs::rename(src, dest) {
            Ok(()) => {
                let _ = sync_parent_dir(dest);
                remove_path_no_follow(&backup);
                let _ = sync_parent_dir(dest);
                Ok(RenameOutcome::Renamed)
            }
            Err(err) => {
                let _ = fs::rename(&backup, dest);
                if is_cross_device_error(&err) {
                    Ok(RenameOutcome::CrossDevice)
                } else {
                    Err(FormatError::io(dest, err))
                }
            }
        }
    } else {
        if !overwrite && fs::symlink_metadata(dest).is_ok() {
            return Err(FormatError::io(
                dest,
                io::Error::new(io::ErrorKind::AlreadyExists, "destination already exists"),
            ));
        }
        match fs::rename(src, dest) {
            Ok(()) => {
                let _ = sync_parent_dir(dest);
                Ok(RenameOutcome::Renamed)
            }
            Err(err) if is_cross_device_error(&err) => Ok(RenameOutcome::CrossDevice),
            Err(err) => Err(FormatError::io(dest, err)),
        }
    }
}

pub fn copy_package_dir_atomic<F>(
    src: &Path,
    dest: &Path,
    overwrite: bool,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<CopyOutcome, FormatError>
where
    F: FnMut(CopyProgress),
{
    validate_relocate_paths(src, dest)?;
    if !overwrite && fs::symlink_metadata(dest).is_ok() {
        return Err(FormatError::io(
            dest,
            io::Error::new(io::ErrorKind::AlreadyExists, "destination already exists"),
        ));
    }

    let mut subdirs = Vec::new();
    let mut files = Vec::new();
    let mut total_bytes = 0u64;
    collect_package_tree(
        src,
        Path::new(""),
        &mut subdirs,
        &mut files,
        &mut total_bytes,
    )?;

    if cancel.load(Ordering::Relaxed) {
        return Ok(CopyOutcome::Cancelled);
    }

    let dest_parent = parent_or_dot(dest);
    fs::create_dir_all(dest_parent).map_err(|e| FormatError::io(dest_parent, e))?;
    let name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("package");
    let staging_dir = dest_parent.join(format!(".{name}.tmp-{}", Uuid::new_v4()));
    fs::create_dir_all(&staging_dir).map_err(|e| FormatError::io(&staging_dir, e))?;
    let mut staging_guard = StagingDirGuard {
        dir: staging_dir.clone(),
        active: true,
    };

    for rel_dir in &subdirs {
        let target_dir = staging_dir.join(rel_dir);
        fs::create_dir_all(&target_dir).map_err(|e| FormatError::io(&target_dir, e))?;
    }

    let mut copied_bytes = 0u64;
    on_progress(CopyProgress {
        copied_bytes,
        total_bytes,
    });
    let mut buf = vec![0u8; COPY_CHUNK_BYTES];
    for rel_file in &files {
        if cancel.load(Ordering::Relaxed) {
            return Ok(CopyOutcome::Cancelled);
        }
        let src_file_path = src.join(rel_file);
        let dst_file_path = staging_dir.join(rel_file);
        let copy_res = copy_single_file(
            &src_file_path,
            &dst_file_path,
            &mut buf,
            cancel,
            &mut copied_bytes,
            total_bytes,
            &mut on_progress,
        )?;
        if copy_res == CopyOutcome::Cancelled {
            return Ok(CopyOutcome::Cancelled);
        }
    }

    for rel_dir in &subdirs {
        let _ = sync_dir(&staging_dir.join(rel_dir));
    }
    let _ = sync_dir(&staging_dir);

    if overwrite && fs::symlink_metadata(dest).is_ok() {
        let backup = dest_parent.join(format!(".m4d-backup-{}", Uuid::new_v4()));
        fs::rename(dest, &backup).map_err(|e| FormatError::io(dest, e))?;
        if let Err(err) = fs::rename(&staging_dir, dest) {
            let _ = fs::rename(&backup, dest);
            return Err(FormatError::io(dest, err));
        }
        staging_guard.active = false;
        let _ = sync_parent_dir(dest);
        remove_path_no_follow(&backup);
        let _ = sync_parent_dir(dest);
    } else {
        if !overwrite && fs::symlink_metadata(dest).is_ok() {
            return Err(FormatError::io(
                dest,
                io::Error::new(io::ErrorKind::AlreadyExists, "destination already exists"),
            ));
        }
        fs::rename(&staging_dir, dest).map_err(|e| FormatError::io(dest, e))?;
        staging_guard.active = false;
        let _ = sync_parent_dir(dest);
    }

    Ok(CopyOutcome::Copied)
}

struct StagingDirGuard {
    dir: PathBuf,
    active: bool,
}

impl Drop for StagingDirGuard {
    fn drop(&mut self) {
        if self.active {
            remove_path_no_follow(&self.dir);
        }
    }
}

fn copy_single_file<F>(
    src_path: &Path,
    dst_path: &Path,
    buf: &mut [u8],
    cancel: &AtomicBool,
    copied_bytes: &mut u64,
    total_bytes: u64,
    on_progress: &mut F,
) -> Result<CopyOutcome, FormatError>
where
    F: FnMut(CopyProgress),
{
    let mut reader = File::open(src_path).map_err(|e| FormatError::io(src_path, e))?;
    let mut writer = File::create(dst_path).map_err(|e| FormatError::io(dst_path, e))?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(CopyOutcome::Cancelled);
        }
        let n = reader.read(buf).map_err(|e| FormatError::io(src_path, e))?;
        if n == 0 {
            break;
        }
        writer
            .write_all(&buf[..n])
            .map_err(|e| FormatError::io(dst_path, e))?;
        *copied_bytes = copied_bytes.saturating_add(n as u64);
        on_progress(CopyProgress {
            copied_bytes: *copied_bytes,
            total_bytes,
        });
    }
    writer
        .sync_all()
        .map_err(|e| FormatError::io(dst_path, e))?;
    Ok(CopyOutcome::Copied)
}

fn collect_package_tree(
    root: &Path,
    rel: &Path,
    subdirs: &mut Vec<PathBuf>,
    files: &mut Vec<PathBuf>,
    total_bytes: &mut u64,
) -> Result<(), FormatError> {
    let cur = if rel.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    let entries = fs::read_dir(&cur).map_err(|e| FormatError::io(&cur, e))?;
    for entry in entries {
        let entry = entry.map_err(|e| FormatError::io(&cur, e))?;
        let ft = entry.file_type().map_err(|e| FormatError::io(&cur, e))?;
        let child_rel = rel.join(entry.file_name());
        let child_path = entry.path();
        if ft.is_symlink() {
            return Err(FormatError::io(
                &child_path,
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "package contains unsupported symlink",
                ),
            ));
        } else if ft.is_dir() {
            subdirs.push(child_rel.clone());
            collect_package_tree(root, &child_rel, subdirs, files, total_bytes)?;
        } else if ft.is_file() {
            let meta =
                fs::symlink_metadata(&child_path).map_err(|e| FormatError::io(&child_path, e))?;
            *total_bytes = total_bytes.saturating_add(meta.len());
            files.push(child_rel);
        } else {
            return Err(FormatError::io(
                &child_path,
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "package contains unsupported filesystem entry",
                ),
            ));
        }
    }
    Ok(())
}

fn validate_relocate_paths(src: &Path, dest: &Path) -> Result<(), FormatError> {
    if dest.file_name().is_none() {
        return Err(FormatError::io(
            dest,
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "destination path has no file name",
            ),
        ));
    }
    let src_canon = fs::canonicalize(src).map_err(|e| FormatError::io(src, e))?;
    let dest_canon = canonical_with_parent_fallback(dest);
    if dest_canon.starts_with(&src_canon) || src_canon.starts_with(&dest_canon) {
        return Err(FormatError::io(
            dest,
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "destination overlaps source package path",
            ),
        ));
    }
    Ok(())
}

fn canonical_with_parent_fallback(path: &Path) -> PathBuf {
    if let Ok(c) = fs::canonicalize(path) {
        return c;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        let parent_dir = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        if let Ok(cp) = fs::canonicalize(parent_dir) {
            return cp.join(name);
        }
    }
    path.to_path_buf()
}

fn parent_or_dot(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn are_different_devices(src: &Path, dest_parent: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(sm), Ok(dm)) = (fs::metadata(src), fs::metadata(dest_parent)) {
            return sm.dev() != dm.dev();
        }
        false
    }
    #[cfg(not(unix))]
    {
        let _ = (src, dest_parent);
        false
    }
}

fn is_cross_device_error(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::CrossesDevices {
        return true;
    }
    #[cfg(unix)]
    {
        err.raw_os_error() == Some(18)
    }
    #[cfg(windows)]
    {
        err.raw_os_error() == Some(17)
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

fn remove_path_no_follow(path: &Path) {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_dir() {
            let _ = fs::remove_dir_all(path);
        } else {
            let _ = fs::remove_file(path);
        }
    }
}

fn collect_manifest_ids_in_dir(wrapper_dir: &Path, out: &mut Vec<Uuid>) {
    let Ok(entries) = fs::read_dir(wrapper_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let manifest_path = entry.path().join("manifest.json");
        if let Ok(bytes) = fs::read(&manifest_path)
            && let Ok(parsed) = serde_json::from_slice::<ManifestIdOnly>(&bytes)
        {
            out.push(parsed.package_identifier);
        }
    }
}

fn resolve_temp_packages_root(scratch_root: Option<&Path>) -> Result<PathBuf, FormatError> {
    let root = match scratch_root {
        Some(path) => path.to_path_buf(),
        None => local_disk_scratch_root()
            .map_err(|e| FormatError::io(Path::new(TEMP_PACKAGES_SUBDIR), e))?,
    };
    Ok(root.join(TEMP_PACKAGES_SUBDIR))
}

fn ignore_not_found(res: io::Result<()>) -> io::Result<()> {
    match res {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn remove_dir_contents_except_lock(dir: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err),
        };
        if entry.file_name() == TEMP_LOCK_FILE {
            continue;
        }
        let path = entry.path();
        let is_real_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
        if is_real_dir {
            ignore_not_found(fs::remove_dir_all(&path))?;
        } else {
            ignore_not_found(fs::remove_file(&path))?;
        }
    }
    Ok(())
}

fn remove_locked_temp_dir(dir: &Path, lock: File) -> io::Result<()> {
    remove_dir_contents_except_lock(dir)?;
    let lock_path = dir.join(TEMP_LOCK_FILE);
    #[cfg(unix)]
    {
        ignore_not_found(fs::remove_file(&lock_path))?;
        ignore_not_found(fs::remove_dir(dir))?;
        drop(lock);
    }
    #[cfg(not(unix))]
    {
        drop(lock);
        ignore_not_found(fs::remove_file(&lock_path))?;
        ignore_not_found(fs::remove_dir(dir))?;
    }
    Ok(())
}

fn is_illegal_filename_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'
        )
}

fn is_windows_reserved_name(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or(stem);
    matches!(
        base.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}
