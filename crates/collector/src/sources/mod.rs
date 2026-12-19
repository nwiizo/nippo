pub mod claude_code;
pub mod codex;
pub mod opencode;
mod remote_envelope;

use anyhow::{Context, Result};
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

/// Characters that would end or change the path part of an SQLite URI.
const SQLITE_URI_PATH: &AsciiSet = &CONTROLS.add(b' ').add(b'#').add(b'?').add(b'%');

/// Open another tool's SQLite store without writing to it.
///
/// After the writer closes a WAL database, the `-wal` and `-shm` files are gone
/// and a read-only connection cannot create the `-shm` it needs. Without a
/// `-wal` file every committed page is in the main file, so it is read as
/// immutable instead. A present `-wal` keeps the original error.
pub(super) fn open_sqlite_read_only(path: &Path) -> Result<Connection> {
    let context = || format!("Failed to open {}", path.display());
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(context)?;
    let readable = conn.query_row("PRAGMA schema_version", [], |_| Ok(()));
    match readable {
        Ok(()) => Ok(conn),
        Err(_) if !wal_path(path).exists() => {
            let path_text = path.to_string_lossy().replace('\\', "/");
            let uri = format!(
                "file:{}?immutable=1",
                utf8_percent_encode(&path_text, SQLITE_URI_PATH)
            );
            Connection::open_with_flags(
                uri,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
            )
            .with_context(context)
        }
        Err(error) => Err(error).with_context(context),
    }
}

fn wal_path(path: &Path) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push("-wal");
    name.into()
}

/// Limit stored prompts by Unicode scalar count, adding a suffix only when cut.
pub(super) fn truncate_prompt(text: &str) -> String {
    match text.char_indices().nth(500) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_string(),
    }
}

pub(super) fn extract_project_from_cwd(cwd: &str) -> String {
    Path::new(cwd)
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| cwd.to_string())
}
