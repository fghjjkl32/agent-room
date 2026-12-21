//! Artifact upload and download. Files are streamed to `<data_dir>/artifacts/<artifact_id>`; the
//! client's file name is only ever kept as a sanitized display name, never used as a path.

use crate::api::{internal, ApiError, Caller, Shared};
use crate::queue::visible_task;
use crate::workspaces::can_see_task;
use crate::store::Store;
use anyhow::Result;
use axum::body::Body;
use axum::extract::{Multipart, Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::{Extension, Json};
use proto::{ArtifactId, ArtifactInfo, MemberId, RoomId, TaskId};
use serde_json::json;
use tokio::io::AsyncWriteExt;

/// Longest display name kept, in bytes.
const MAX_NAME_BYTES: usize = 200;
/// Longest `task_id` form field accepted.
const MAX_FIELD_BYTES: usize = 256;

/// Basename only: path separators, control characters, surrounding blanks and trailing dots are
/// dropped, and the characters Windows refuses (`: < > " | ? *`) become `_`; `file` if nothing
/// usable is left. A Windows device name (`CON`, `nul.txt`, ...) gets a leading `_`. Members save
/// files under this name, so it must not be drive-relative (`C:x.exe`) or a device on Windows.
pub(crate) fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base.chars().filter(|c| !c.is_control()).map(|c| if matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*') { '_' } else { c }).collect();
    let mut name = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    if name.is_empty() {
        return "file".into();
    }
    if is_windows_device_name(&name) {
        name.insert(0, '_');
    }
    if name.len() > MAX_NAME_BYTES {
        let mut cut = MAX_NAME_BYTES;
        while !name.is_char_boundary(cut) {
            cut -= 1;
        }
        name.truncate(cut);
    }
    name
}

/// `CON`, `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$`, `COM1`-`COM9`, `LPT1`-`LPT9`, in any case and
/// with any extension.
fn is_windows_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_lowercase();
    match stem.as_str() {
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$" => true,
        s => (s.starts_with("com") || s.starts_with("lpt")) && matches!(&s[3..], "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"),
    }
}

/// `attachment; filename="<ascii fallback>"` plus RFC 5987 `filename*` when the name needs it.
pub(crate) fn content_disposition(name: &str) -> String {
    let fallback: String =
        name.chars().map(|c| if c.is_ascii() && !c.is_ascii_control() && !matches!(c, '"' | '\\' | ';' | '%') { c } else { '_' }).collect();
    let mut out = format!("attachment; filename=\"{fallback}\"");
    if fallback != name {
        let mut enc = String::new();
        for b in name.bytes() {
            if b.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&b) {
                enc.push(b as char);
            } else {
                enc.push_str(&format!("%{b:02X}"));
            }
        }
        out.push_str(&format!("; filename*=UTF-8''{enc}"));
    }
    out
}

pub(crate) struct ArtifactRow {
    pub name: String,
    pub size: u64,
    pub task: Option<TaskId>,
}

impl Store {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn insert_artifact(
        &mut self,
        id: &ArtifactId,
        room: &RoomId,
        task: Option<&TaskId>,
        name: &str,
        size: u64,
        uploader: &MemberId,
        now: i64,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO artifacts (id, room_id, task_id, name, path, size, uploaded_by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            (id.as_str(), room.as_str(), task.map(|t| t.as_str()), name, format!("artifacts/{id}"), size as i64, uploader.as_str(), now),
        )?;
        Store::audit(&tx, uploader.as_str(), "artifact_uploaded", id.as_str(), now)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn task_artifacts(&self, task: &TaskId) -> Result<Vec<ArtifactInfo>> {
        let mut stmt = self.conn.prepare("SELECT id, name, size, uploaded_by, created_at FROM artifacts WHERE task_id = ?1 ORDER BY created_at, rowid")?;
        let rows = stmt.query_map([task.as_str()], |r| {
            Ok(ArtifactInfo {
                id: ArtifactId(r.get(0)?),
                name: r.get(1)?,
                size: r.get::<_, i64>(2)? as u64,
                uploaded_by: MemberId(r.get(3)?),
                created_at: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn artifact(&self, id: &ArtifactId) -> Result<Option<ArtifactRow>> {
        let mut stmt = self.conn.prepare("SELECT name, size, task_id FROM artifacts WHERE id = ?1")?;
        let mut rows = stmt.query([id.as_str()])?;
        rows.next()?
            .map(|r| Ok(ArtifactRow { name: r.get(0)?, size: r.get::<_, i64>(1)? as u64, task: r.get::<_, Option<String>>(2)?.map(TaskId) }))
            .transpose()
    }
}

fn bad_multipart(_: axum::extract::multipart::MultipartError) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, "bad_multipart")
}

/// Streams one multipart upload to disk. Fields: optional `task_id` (text), `file` (the first one
/// is stored). Answers `{artifact_id}`; 413 once the file passes the configured limit.
pub(crate) async fn upload(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    mut multipart: Multipart,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = ArtifactId::new();
    let dir = state.data_dir.join("artifacts");
    let path = dir.join(id.as_str());
    let result = receive(&state, &mut multipart, &path).await;
    let (name, size, task) = match result {
        Ok(v) => v,
        Err(e) => {
            let _ = tokio::fs::remove_file(&path).await;
            return Err(e);
        }
    };
    let stored = (|| {
        let mut store = state.store.lock().unwrap();
        if let Some(t) = &task {
            visible_task(&store, t, &member)?;
        }
        store.insert_artifact(&id, &state.room_id, task.as_ref(), &name, size, &member, state.now()).map_err(internal)
    })();
    if let Err(e) = stored {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(e);
    }
    Ok(Json(json!({ "artifact_id": id })))
}

async fn receive(state: &Shared, multipart: &mut Multipart, path: &std::path::Path) -> Result<(String, u64, Option<TaskId>), ApiError> {
    let mut task = None;
    let mut file: Option<(String, u64)> = None;
    while let Some(mut field) = multipart.next_field().await.map_err(bad_multipart)? {
        match field.name() {
            Some("task_id") => {
                let mut buf = Vec::new();
                while let Some(chunk) = field.chunk().await.map_err(bad_multipart)? {
                    buf.extend_from_slice(&chunk);
                    if buf.len() > MAX_FIELD_BYTES {
                        return Err(ApiError(StatusCode::BAD_REQUEST, "bad_task_id"));
                    }
                }
                let text = String::from_utf8(buf).map_err(|_| ApiError(StatusCode::BAD_REQUEST, "bad_task_id"))?;
                task = Some(TaskId(text.trim().to_string()));
            }
            Some("file") if file.is_none() => {
                let name = sanitize_filename(field.file_name().unwrap_or(""));
                let mut out = tokio::fs::OpenOptions::new().write(true).create_new(true).open(path).await.map_err(internal)?;
                let mut size: u64 = 0;
                while let Some(chunk) = field.chunk().await.map_err(bad_multipart)? {
                    size += chunk.len() as u64;
                    if size > state.artifact_max_bytes {
                        return Err(ApiError(StatusCode::PAYLOAD_TOO_LARGE, "artifact_too_large"));
                    }
                    out.write_all(&chunk).await.map_err(internal)?;
                }
                out.flush().await.map_err(internal)?;
                file = Some((name, size));
            }
            _ => {}
        }
    }
    let (name, size) = file.ok_or(ApiError(StatusCode::BAD_REQUEST, "no_file"))?;
    Ok((name, size, task))
}

/// The files uploaded for a task, oldest first (`GET /v1/tasks/{id}/artifacts`).
pub(crate) async fn list_for_task(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<Vec<ArtifactInfo>>, ApiError> {
    let id = TaskId(id);
    let store = state.store.lock().unwrap();
    visible_task(&store, &id, &member)?;
    store.task_artifacts(&id).map(Json).map_err(internal)
}

pub(crate) async fn download(
    State(state): State<Shared>,
    Extension(Caller(member)): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let id = ArtifactId(id);
    let row = {
        let unknown = || ApiError(StatusCode::NOT_FOUND, "unknown_artifact");
        let store = state.store.lock().unwrap();
        let row = store.artifact(&id).map_err(internal)?.ok_or_else(unknown)?;
        // An artifact of a shared-workspace item exists only for the item's participants.
        if let Some(task) = row.task.as_ref().map(|t| store.task(t)).transpose().map_err(internal)?.flatten() {
            if !can_see_task(&store, &task, &member).map_err(internal)? {
                return Err(unknown());
            }
        }
        row
    };
    let file = tokio::fs::File::open(state.data_dir.join("artifacts").join(id.as_str())).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ApiError(StatusCode::NOT_FOUND, "artifact_file_missing")
        } else {
            internal(e)
        }
    })?;
    let disposition = HeaderValue::from_str(&content_disposition(&row.name)).map_err(internal)?;
    let mut resp = Response::new(Body::from_stream(tokio_util::io::ReaderStream::new(file)));
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(row.size));
    h.insert(header::CONTENT_DISPOSITION, disposition);
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_reduced_to_a_basename() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_filename("C:\\x\\y.txt"), "y.txt");
        assert_eq!(sanitize_filename(".."), "file");
        assert_eq!(sanitize_filename("a/"), "file");
        assert_eq!(sanitize_filename(""), "file");
        assert_eq!(sanitize_filename("a\nb.txt"), "ab.txt");
        assert!(sanitize_filename(&"가".repeat(300)).len() <= MAX_NAME_BYTES);
        assert_eq!(sanitize_filename("C:powershell.exe"), "C_powershell.exe");
        assert_eq!(sanitize_filename("a<b>|?*\"c\".txt"), "a_b_____c_.txt");
        assert_eq!(sanitize_filename("x. . "), "x");
        assert_eq!(sanitize_filename("..."), "file");
        assert_eq!(sanitize_filename("CON"), "_CON");
        assert_eq!(sanitize_filename("nul.txt"), "_nul.txt");
        assert_eq!(sanitize_filename("lpt3.log"), "_lpt3.log");
        assert_eq!(sanitize_filename("console.log"), "console.log");
        assert_eq!(sanitize_filename("보고서 (최종).hwp"), "보고서 (최종).hwp");
    }
}
