use crate::error::AnnotationError;
use m4d_format::os::sync_parent_dir;
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, params};
use std::fs;
use std::io;
use std::path::Path;
use tempfile::TempPath;
use uuid::Uuid;

pub(crate) fn save_sqlite_atomic(
    conn: &Connection,
    destination: &Path,
) -> Result<(), AnnotationError> {
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| AnnotationError::io(parent, e))?;
    let tmp_path =
        TempPath::try_from_path(parent.join(format!(".m4d-sqlite-{}.tmp", Uuid::new_v4())))
            .map_err(|e| AnnotationError::io(parent, e))?;
    if let Some(tmp_str) = tmp_path.to_str() {
        if let Err(err) = conn.execute("VACUUM INTO ?1", params![tmp_str]) {
            remove_sqlite_journal(&tmp_path);
            return Err(AnnotationError::Sqlite(err));
        }
    } else {
        let local_tmp = TempPath::try_from_path(
            std::env::temp_dir().join(format!(".m4d-sqlite-{}.tmp", Uuid::new_v4())),
        )
        .map_err(|e| AnnotationError::io(std::env::temp_dir(), e))?;
        let local_str = local_tmp.to_str().ok_or_else(|| {
            AnnotationError::InvalidInput("temporary directory path is not valid UTF-8".into())
        })?;
        if let Err(err) = conn.execute("VACUUM INTO ?1", params![local_str]) {
            remove_sqlite_journal(&local_tmp);
            return Err(AnnotationError::Sqlite(err));
        }
        fs::copy(&local_tmp, &tmp_path).map_err(|e| AnnotationError::io(&tmp_path, e))?;
    }
    {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&tmp_path)
            .map_err(|e| AnnotationError::io(&tmp_path, e))?;
        file.sync_all()
            .map_err(|e| AnnotationError::io(&tmp_path, e))?;
    }
    tmp_path
        .persist(destination)
        .map_err(|e| AnnotationError::io(destination, e.error))?;
    let _ = sync_parent_dir(destination);
    Ok(())
}

pub(crate) fn open_sqlite_readonly(path: &Path) -> Result<Connection, AnnotationError> {
    if !path.exists() {
        return Err(AnnotationError::io(
            path,
            io::Error::new(io::ErrorKind::NotFound, "sqlite file not found"),
        ));
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let first_err = match Connection::open_with_flags(path, flags) {
        Ok(conn) => match conn
            .query_row("SELECT 1 FROM sqlite_master LIMIT 1", [], |_| Ok(()))
            .optional()
        {
            Ok(_) => return Ok(conn),
            Err(err) => err,
        },
        Err(err) => err,
    };

    if should_try_immutable(&first_err) && !has_non_empty_wal_sidecar(path) {
        let uri = sqlite_immutable_uri(path)?;
        let conn = Connection::open_with_flags(&uri, flags | OpenFlags::SQLITE_OPEN_URI)?;
        let _ = conn
            .query_row("SELECT 1 FROM sqlite_master LIMIT 1", [], |_| Ok(()))
            .optional()?;
        return Ok(conn);
    }
    Err(AnnotationError::Sqlite(first_err))
}

fn should_try_immutable(err: &rusqlite::Error) -> bool {
    matches!(
        err.sqlite_error_code(),
        Some(
            ErrorCode::ReadOnly
                | ErrorCode::CannotOpen
                | ErrorCode::SystemIoFailure
                | ErrorCode::PermissionDenied
                | ErrorCode::FileLockingProtocolFailed
        )
    )
}

fn remove_sqlite_journal(path: &Path) {
    let mut journal = path.as_os_str().to_os_string();
    journal.push("-journal");
    let _ = fs::remove_file(Path::new(&journal));
}

fn has_non_empty_wal_sidecar(path: &Path) -> bool {
    if single_wal_sidecar_present(path) {
        return true;
    }
    match fs::canonicalize(path) {
        Ok(canon) if canon != path => single_wal_sidecar_present(&canon),
        Ok(_) => false,
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}

fn single_wal_sidecar_present(path: &Path) -> bool {
    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    match fs::metadata(Path::new(&wal)) {
        Ok(m) => m.len() > 0,
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}

fn sqlite_immutable_uri(path: &Path) -> Result<String, AnnotationError> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| AnnotationError::io(path, e))?
            .join(path)
    };
    let raw = abs.to_str().ok_or_else(|| {
        AnnotationError::InvalidInput("SQLite path is not valid UTF-8 for URI open".into())
    })?;
    let trimmed = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!("//{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.to_string()
    };
    #[cfg(windows)]
    let normalized = trimmed.replace('\\', "/");
    #[cfg(not(windows))]
    let normalized = trimmed;
    let encoded = normalized
        .replace('%', "%25")
        .replace('?', "%3F")
        .replace('#', "%23");
    if encoded.starts_with('/') {
        Ok(format!("file://{encoded}?immutable=1"))
    } else {
        Ok(format!("file:///{encoded}?immutable=1"))
    }
}
