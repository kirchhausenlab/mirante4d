use crate::error::AnnotationError;
use m4d_format::os::{local_disk_scratch_root, open_exclusive_lock, write_file_atomic};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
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
}

pub struct AnnotationSessionDir {
    dir: PathBuf,
    metadata: SessionMetadata,
    _lock: File,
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
        let lock = open_exclusive_lock(&lock_path).map_err(|_| AnnotationError::SessionLocked)?;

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
        let meta_bytes = serde_json::to_vec_pretty(&metadata)
            .map_err(|e| AnnotationError::InvalidInput(e.to_string()))?;
        write_file_atomic(&dir.join("session.json"), &meta_bytes, true)
            .map_err(|e| AnnotationError::io(dir.join("session.json"), e))?;

        Ok(Self {
            dir,
            metadata,
            _lock: lock,
            clean_exit: false,
        })
    }

    pub fn recover(session: &RecoverableSession) -> Result<Self, AnnotationError> {
        let lock_path = session.dir.join("session.lock");
        let lock = open_exclusive_lock(&lock_path).map_err(|_| AnnotationError::SessionLocked)?;
        Ok(Self {
            dir: session.dir.clone(),
            metadata: session.metadata.clone(),
            _lock: lock,
            clean_exit: false,
        })
    }

    pub fn discard(session: &RecoverableSession) -> Result<(), AnnotationError> {
        let lock_path = session.dir.join("session.lock");
        let _lock = open_exclusive_lock(&lock_path).map_err(|_| AnnotationError::SessionLocked)?;
        drop(_lock);
        fs::remove_dir_all(&session.dir).map_err(|e| AnnotationError::io(&session.dir, e))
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
            let lock_path = dir.join("session.lock");
            let Ok(lock) = open_exclusive_lock(&lock_path) else {
                continue;
            };
            drop(lock);
            let meta_path = dir.join("session.json");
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
            let has_segmentation = sqlite_has_user_channels(&seg_path);
            let has_tracks = sqlite_has_user_channels(&tr_path);
            if has_segmentation || has_tracks {
                found.push(RecoverableSession {
                    dir,
                    metadata,
                    has_segmentation,
                    has_tracks,
                });
            } else {
                let _ = fs::remove_dir_all(&dir);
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

    pub fn mark_clean_close(&mut self) {
        self.clean_exit = true;
    }
}

impl Drop for AnnotationSessionDir {
    fn drop(&mut self) {
        if self.clean_exit {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

fn sqlite_has_user_channels(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    let Ok(conn) = rusqlite::Connection::open(path) else {
        return false;
    };
    let has_ro_col: bool = conn
        .prepare("SELECT read_only FROM channels LIMIT 1")
        .is_ok();
    let sql = if has_ro_col {
        "SELECT EXISTS(SELECT 1 FROM channels WHERE read_only = 0)"
    } else {
        "SELECT EXISTS(SELECT 1 FROM channels)"
    };
    conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0) != 0
}

fn resolve_sessions_base(scratch_root: Option<&Path>, package_id: Uuid) -> PathBuf {
    let root = scratch_root.map(Path::to_path_buf).unwrap_or_else(|| {
        local_disk_scratch_root().unwrap_or_else(|_| std::env::temp_dir().join("mirante4d"))
    });
    root.join("sessions").join(package_id.to_string())
}
