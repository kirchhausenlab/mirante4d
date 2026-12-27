use crate::error::AnnotationError;
use m4d_format::os::{
    local_disk_scratch_root, open_exclusive_lock, open_existing_exclusive_lock, write_file_atomic,
};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMetadata {
    pub session_id: Uuid,
    pub package_id: Uuid,
    pub dataset_name: String,
    pub created_unix_secs: u64,
}

#[derive(Debug, Clone)]
pub struct RecoverableSession {
    pub dir: PathBuf,
    pub metadata: SessionMetadata,
    pub has_segmentation: bool,
    pub has_tracks: bool,
    pub has_rois: bool,
}

pub struct AnnotationSessionDir {
    dir: PathBuf,
    metadata: SessionMetadata,
    lock: Option<File>,
    clean_exit: bool,
}

impl AnnotationSessionDir {
    pub fn create_new(
        scratch_root: Option<&Path>,
        package_id: Uuid,
        dataset_name: &str,
    ) -> Result<Self, AnnotationError> {
        let base = resolve_sessions_base(scratch_root, package_id);
        fs::create_dir_all(&base).map_err(|e| AnnotationError::io(&base, e))?;

        let session_id = Uuid::new_v4();
        let dir = base.join(session_id.to_string());
        fs::create_dir_all(&dir).map_err(|e| AnnotationError::io(&dir, e))?;

        let lock_path = dir.join("session.lock");
        let lock = match open_exclusive_lock(&lock_path) {
            Ok(lock) => lock,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                return Err(AnnotationError::SessionLocked);
            }
            Err(err) => {
                let _ = fs::remove_dir_all(&dir);
                return Err(AnnotationError::io(&lock_path, err));
            }
        };

        let created_unix_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let metadata = SessionMetadata {
            session_id,
            package_id,
            dataset_name: dataset_name.to_string(),
            created_unix_secs,
        };
        let meta_path = dir.join("session.json");
        let meta_bytes = match serde_json::to_vec_pretty(&metadata) {
            Ok(bytes) => bytes,
            Err(err) => {
                let _ = remove_locked_session_dir(&dir, lock);
                return Err(AnnotationError::InvalidInput(err.to_string()));
            }
        };
        if let Err(err) = write_file_atomic(&meta_path, &meta_bytes, true) {
            let _ = remove_locked_session_dir(&dir, lock);
            return Err(AnnotationError::io(&meta_path, err));
        }

        Ok(Self {
            dir,
            metadata,
            lock: Some(lock),
            clean_exit: false,
        })
    }

    pub fn recover(session: &RecoverableSession) -> Result<Self, AnnotationError> {
        let lock_path = session.dir.join("session.lock");
        let lock = open_existing_exclusive_lock(&lock_path)
            .map_err(|err| map_lock_error(&lock_path, err))?;
        let meta_path = session.dir.join("session.json");
        let bytes = fs::read(&meta_path).map_err(|e| AnnotationError::io(&meta_path, e))?;
        let metadata: SessionMetadata = serde_json::from_slice(&bytes)
            .map_err(|e| AnnotationError::InvalidInput(e.to_string()))?;
        if metadata.session_id != session.metadata.session_id
            || metadata.package_id != session.metadata.package_id
        {
            return Err(AnnotationError::InvalidInput(
                "session metadata mismatch".into(),
            ));
        }
        Ok(Self {
            dir: session.dir.clone(),
            metadata,
            lock: Some(lock),
            clean_exit: false,
        })
    }

    pub fn discard(session: &RecoverableSession) -> Result<(), AnnotationError> {
        let lock_path = session.dir.join("session.lock");
        let lock = match open_existing_exclusive_lock(&lock_path) {
            Ok(lock) => lock,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if !session.dir.exists() {
                    return Ok(());
                }
                if ignore_not_found(fs::remove_dir(&session.dir)).is_ok() {
                    return Ok(());
                }
                return Err(AnnotationError::io(&lock_path, err));
            }
            Err(err) => return Err(map_lock_error(&lock_path, err)),
        };
        remove_locked_session_dir(&session.dir, lock)
            .map_err(|e| AnnotationError::io(&session.dir, e))
    }

    pub fn find_recoverable(
        scratch_root: Option<&Path>,
        package_id: Uuid,
    ) -> Vec<RecoverableSession> {
        let base = resolve_sessions_base(scratch_root, package_id);
        let Ok(entries) = fs::read_dir(&base) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let meta_path = dir.join("session.json");
            if !meta_path.exists() {
                continue;
            }
            let lock_path = dir.join("session.lock");
            let Ok(lock) = open_existing_exclusive_lock(&lock_path) else {
                continue;
            };
            let Ok(bytes) = fs::read(&meta_path) else {
                continue;
            };
            let Ok(metadata) = serde_json::from_slice::<SessionMetadata>(&bytes) else {
                continue;
            };
            if metadata.package_id != package_id {
                continue;
            }
            let seg_path = dir.join("segmentation.sqlite");
            let tr_path = dir.join("tracks.sqlite");
            let roi_path = dir.join("rois.sqlite");
            let seg_probe = sqlite_probe_table(
                &seg_path,
                "channels",
                "SELECT EXISTS(SELECT 1 FROM channels WHERE read_only = 0)",
            );
            let track_probe = sqlite_probe_table(
                &tr_path,
                "track_channels",
                "SELECT EXISTS(SELECT 1 FROM track_channels)",
            );
            let roi_probe =
                sqlite_probe_table(&roi_path, "rois", "SELECT EXISTS(SELECT 1 FROM rois)");
            match (seg_probe, track_probe, roi_probe) {
                (SqliteProbe::HasData, _, _)
                | (_, SqliteProbe::HasData, _)
                | (_, _, SqliteProbe::HasData) => {
                    drop(lock);
                    found.push(RecoverableSession {
                        dir,
                        metadata,
                        has_segmentation: seg_probe == SqliteProbe::HasData,
                        has_tracks: track_probe == SqliteProbe::HasData,
                        has_rois: roi_probe == SqliteProbe::HasData,
                    });
                }
                (SqliteProbe::Empty, SqliteProbe::Empty, SqliteProbe::Empty) => {
                    let _ = remove_locked_session_dir(&dir, lock);
                }
                _ => {}
            }
        }
        found.sort_by_key(|s| std::cmp::Reverse(s.metadata.created_unix_secs));
        found
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn metadata(&self) -> &SessionMetadata {
        &self.metadata
    }

    pub fn segmentation_db_path(&self) -> PathBuf {
        self.dir.join("segmentation.sqlite")
    }

    pub fn tracks_db_path(&self) -> PathBuf {
        self.dir.join("tracks.sqlite")
    }

    pub fn rois_db_path(&self) -> PathBuf {
        self.dir.join("rois.sqlite")
    }

    pub fn mark_clean_close(&mut self) {
        self.clean_exit = true;
    }
}

impl Drop for AnnotationSessionDir {
    fn drop(&mut self) {
        if self.clean_exit
            && let Some(lock) = self.lock.take()
        {
            let _ = remove_locked_session_dir(&self.dir, lock);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SqliteProbe {
    HasData,
    Empty,
    Error,
}

fn map_lock_error(lock_path: &Path, err: io::Error) -> AnnotationError {
    if err.kind() == io::ErrorKind::WouldBlock {
        AnnotationError::SessionLocked
    } else {
        AnnotationError::io(lock_path, err)
    }
}

fn ignore_not_found(res: io::Result<()>) -> io::Result<()> {
    match res {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn remove_session_contents_except_lock(dir: &Path) -> io::Result<()> {
    ignore_not_found(fs::remove_file(dir.join("session.json")))?;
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
        if entry.file_name() == "session.lock" {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            ignore_not_found(fs::remove_dir_all(&path))?;
        } else {
            ignore_not_found(fs::remove_file(&path))?;
        }
    }
    Ok(())
}

fn remove_locked_session_dir(dir: &Path, lock: File) -> io::Result<()> {
    remove_session_contents_except_lock(dir)?;
    let lock_path = dir.join("session.lock");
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
    if let Some(parent) = dir.parent() {
        let _ = fs::remove_dir(parent);
    }
    Ok(())
}

pub fn remove_orphan_sessions_for_package(scratch_root: Option<&Path>, package_id: Uuid) {
    let base = resolve_sessions_base(scratch_root, package_id);
    let Ok(entries) = fs::read_dir(&base) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let dir = entry.path();
        let lock_path = dir.join("session.lock");
        let Ok(lock) = open_existing_exclusive_lock(&lock_path) else {
            continue;
        };
        let _ = remove_locked_session_dir(&dir, lock);
    }
    let _ = fs::remove_dir(&base);
}

fn sqlite_probe_table(path: &Path, table: &str, query: &str) -> SqliteProbe {
    if !path.exists() {
        return SqliteProbe::Empty;
    }
    let Ok(conn) = rusqlite::Connection::open(path) else {
        return SqliteProbe::Error;
    };
    let table_exists = match conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |r| r.get::<_, i64>(0),
    ) {
        Ok(v) => v != 0,
        Err(_) => return SqliteProbe::Error,
    };
    if !table_exists {
        return SqliteProbe::Empty;
    }
    match conn.query_row(query, [], |r| r.get::<_, i64>(0)) {
        Ok(v) if v != 0 => SqliteProbe::HasData,
        Ok(_) => SqliteProbe::Empty,
        Err(_) => SqliteProbe::Error,
    }
}

fn resolve_sessions_base(scratch_root: Option<&Path>, package_id: Uuid) -> PathBuf {
    let root = scratch_root.map(Path::to_path_buf).unwrap_or_else(|| {
        local_disk_scratch_root().unwrap_or_else(|_| std::env::temp_dir().join("mirante4d"))
    });
    root.join("sessions").join(package_id.to_string())
}
