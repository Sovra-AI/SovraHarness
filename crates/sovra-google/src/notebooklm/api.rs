//! HTTP implementation for Google's official Personal Gemini Notebook API (`v1`)
//! and Enterprise `NotebookLM` / Discovery Engine API (`v1alpha`).

use std::io::Read as _;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(not(test))]
use futures::StreamExt as _;
use reqwest::header::{AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, HeaderMap, HeaderValue};
use serde_json::{Map, Value, json};
use sovra_core::notebooklm::{
    ACCOUNT_NOT_INITIALIZED_MESSAGE, MAX_UPLOAD_BYTES, NotebookLmAccount, NotebookLmError,
    NotebookLmMode, NotebookLmRequest, PERSONAL_API_BASE, PERSONAL_UPLOAD_BASE, UNTRUSTED,
    WORKSPACE_UNSUPPORTED_MESSAGE, clip_text, default_page_size, validate_upload_mime,
};

use crate::http::JSON_LIMIT;

/// Personal `uploadType=multipart` cutoff (4 MiB). Larger files use resumable upload.
const MULTIPART_THRESHOLD_BYTES: u64 = 4 * 1024 * 1024;
/// Upload request timeout for large binary transfers (up to 200 MiB).
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(300);
/// Chunk size used when streaming binary files from disk.
#[cfg(not(test))]
const UPLOAD_CHUNK_BYTES: usize = 256 * 1024;
/// Per-field text cap so prompt payloads stay compact and bounded.
const MAX_TEXT_FIELD_CHARS: usize = 20_000;
/// Maximum nesting depth when normalizing/clipping provider JSON.
const MAX_JSON_DEPTH: usize = 16;
/// Maximum size of error body read for classification (never forwarded verbatim).
const ERROR_BODY_LIMIT: usize = 64 * 1024;
/// Header name sent on every Google API call (except resumable upload step 2).
const USER_PROJECT_HEADER: &str = "x-goog-user-project";

/// Optional endpoint overrides used exclusively by unit tests with a local `TcpListener`.
#[derive(Debug, Clone)]
pub(crate) struct BaseUrlsOverride {
    pub(crate) api_base: String,
    pub(crate) upload_base: String,
}

#[derive(Debug)]
pub(crate) enum ApiError {
    Unauthorized,
    Final(NotebookLmError),
}

impl ApiError {
    pub(crate) fn into_notebooklm(self) -> NotebookLmError {
        match self {
            Self::Unauthorized => NotebookLmError::SignInNeeded(
                "NotebookLM asked Sovra to sign in again. Open Connections and press Sign in again.".into(),
            ),
            Self::Final(err) => err,
        }
    }
}

struct RetryableRateLimit {
    retry_after_secs: Option<u64>,
    message: String,
}

enum HttpOutcome {
    Ok(Value, HeaderMap),
    Unauthorized,
    RateLimited(RetryableRateLimit),
    Final(NotebookLmError),
}

pub(crate) async fn call(
    http: &reqwest::Client,
    token: &str,
    account: &NotebookLmAccount,
    request: &NotebookLmRequest,
    base_urls: Option<&BaseUrlsOverride>,
) -> Result<Value, ApiError> {
    let result = match account.mode {
        NotebookLmMode::Personal => {
            let api_base = base_urls.map_or(PERSONAL_API_BASE, |o| o.api_base.as_str());
            let upload_base = base_urls.map_or(PERSONAL_UPLOAD_BASE, |o| o.upload_base.as_str());
            let allow_test_upload_host = base_urls.map(|o| o.upload_base.as_str());
            call_personal(
                http,
                token,
                account.project_id.trim(),
                api_base,
                upload_base,
                allow_test_upload_host,
                request,
            )
            .await
        }
        NotebookLmMode::Enterprise => {
            let api_base =
                base_urls.map_or_else(|| account.location.api_base(), |o| o.api_base.as_str());
            let upload_base = base_urls.map_or_else(
                || account.location.upload_base(),
                |o| o.upload_base.as_str(),
            );
            let parent = format!(
                "projects/{}/locations/{}/notebooks",
                account.project_id.trim(),
                account.location.slug()
            );
            call_enterprise(
                http,
                token,
                account.project_id.trim(),
                api_base,
                upload_base,
                &parent,
                request,
            )
            .await
        }
    };
    let raw =
        result.map_err(|err| enrich_api_error(err, account.mode, account.project_id.trim()))?;
    Ok(wrap_untrusted(raw))
}

fn enrich_api_error(err: ApiError, mode: NotebookLmMode, project_id: &str) -> ApiError {
    let ApiError::Final(NotebookLmError::Failed(msg)) = err else {
        return err;
    };
    let api_name = match mode {
        NotebookLmMode::Personal => "Gemini Notebook API (notebook.googleapis.com)",
        NotebookLmMode::Enterprise => "Discovery Engine API (discoveryengine.googleapis.com)",
    };
    let replaced = msg
        .replace("{API_NAME}", api_name)
        .replace("{PROJECT_ID}", project_id);
    ApiError::Final(NotebookLmError::Failed(replaced))
}

fn auth_headers(token: &str, project_id: &str) -> Result<HeaderMap, ApiError> {
    let mut headers = HeaderMap::new();
    let bearer = HeaderValue::from_str(&format!("Bearer {token}"))
        .map_err(|_| ApiError::Final(NotebookLmError::Failed("Invalid sign-in token.".into())))?;
    let project = HeaderValue::from_str(project_id).map_err(|_| {
        ApiError::Final(NotebookLmError::InvalidInput(
            "Invalid Google Cloud project ID header.".into(),
        ))
    })?;
    headers.insert(AUTHORIZATION, bearer);
    headers.insert(USER_PROJECT_HEADER, project);
    Ok(headers)
}

async fn call_personal(
    http: &reqwest::Client,
    token: &str,
    project_id: &str,
    api_base: &str,
    upload_base: &str,
    allow_test_upload_host: Option<&str>,
    request: &NotebookLmRequest,
) -> Result<Value, ApiError> {
    let headers = auth_headers(token, project_id)?;
    match request {
        NotebookLmRequest::ListNotebooks {
            page_size,
            page_token,
            owned_only,
        } => {
            let mut url = parse_endpoint(&format!("{api_base}/notebooks"))?;
            {
                let mut pairs = url.query_pairs_mut();
                pairs.append_pair(
                    "pageSize",
                    &default_page_size(*page_size, NotebookLmMode::Personal).to_string(),
                );
                if let Some(token) = page_token
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    pairs.append_pair("pageToken", token);
                }
                if let Some(owned) = owned_only {
                    pairs.append_pair("filter", &format!("notebook.is_owner = {owned}"));
                }
            }
            send_with_retry(|| http.get(url.clone()).headers(headers.clone())).await
        }
        NotebookLmRequest::GetNotebook { notebook_id } => {
            let id = notebook_id.trim();
            let url = format!("{api_base}/notebooks/{id}");
            send_with_retry(|| http.get(&url).headers(headers.clone())).await
        }
        NotebookLmRequest::CreateNotebook { title } => {
            let url = format!("{api_base}/notebooks");
            let body = json!({ "displayName": title.trim() });
            send_with_retry(|| http.post(&url).headers(headers.clone()).json(&body)).await
        }
        NotebookLmRequest::RenameNotebook { notebook_id, title } => {
            let id = notebook_id.trim();
            let mut url = parse_endpoint(&format!("{api_base}/notebooks/{id}"))?;
            url.query_pairs_mut()
                .append_pair("updateMask", "displayName");
            let body = json!({ "displayName": title.trim() });
            send_with_retry(|| http.patch(url.clone()).headers(headers.clone()).json(&body)).await
        }
        NotebookLmRequest::ListSources {
            notebook_id,
            page_size,
            page_token,
        } => {
            let id = notebook_id.trim();
            let mut url = parse_endpoint(&format!("{api_base}/notebooks/{id}/sources"))?;
            {
                let mut pairs = url.query_pairs_mut();
                pairs.append_pair(
                    "pageSize",
                    &default_page_size(*page_size, NotebookLmMode::Personal).to_string(),
                );
                if let Some(token) = page_token
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    pairs.append_pair("pageToken", token);
                }
            }
            send_with_retry(|| http.get(url.clone()).headers(headers.clone())).await
        }
        NotebookLmRequest::GetSource {
            notebook_id,
            source_id,
        } => {
            let url = format!(
                "{api_base}/notebooks/{}/sources/{}",
                notebook_id.trim(),
                source_id.trim()
            );
            let value = send_with_retry(|| http.get(&url).headers(headers.clone())).await?;
            Ok(normalize_source_status(value))
        }
        NotebookLmRequest::AddWebSource {
            notebook_id,
            display_name,
            url,
        } => {
            let endpoint = format!("{api_base}/notebooks/{}/sources", notebook_id.trim());
            let body = json!({
                "displayName": display_name.trim(),
                "webContent": { "url": url.trim() },
            });
            send_with_retry(|| http.post(&endpoint).headers(headers.clone()).json(&body)).await
        }
        NotebookLmRequest::AddTextSource {
            notebook_id,
            display_name,
            content,
            mime_type,
        } => {
            let endpoint = format!("{api_base}/notebooks/{}/sources", notebook_id.trim());
            let normalized_mime = match mime_type.trim().to_ascii_lowercase().as_str() {
                "text/markdown" => "text/markdown",
                _ => "text/plain",
            };
            let body = json!({
                "displayName": display_name.trim(),
                "mimeType": normalized_mime,
                "textContent": { "content": content },
            });
            send_with_retry(|| http.post(&endpoint).headers(headers.clone()).json(&body)).await
        }
        NotebookLmRequest::UploadFileSource {
            notebook_id,
            display_name,
            mime_type,
            local_path,
        } => {
            personal_upload(
                http,
                &headers,
                upload_base,
                allow_test_upload_host,
                notebook_id.trim(),
                display_name.trim(),
                mime_type.trim(),
                local_path,
            )
            .await
        }
        // Core validation already rejects Enterprise-only requests in Personal mode.
        _ => Err(ApiError::Final(NotebookLmError::NotAllowed(
            "That action isn't available in Personal NotebookLM mode.".into(),
        ))),
    }
}

async fn call_enterprise(
    http: &reqwest::Client,
    token: &str,
    project_id: &str,
    api_base: &str,
    upload_base: &str,
    parent: &str,
    request: &NotebookLmRequest,
) -> Result<Value, ApiError> {
    let headers = auth_headers(token, project_id)?;
    match request {
        NotebookLmRequest::ListNotebooks {
            page_size,
            page_token,
            ..
        } => {
            let mut url = parse_endpoint(&format!("{api_base}/{parent}:listRecentlyViewed"))?;
            {
                let mut pairs = url.query_pairs_mut();
                pairs.append_pair(
                    "pageSize",
                    &default_page_size(*page_size, NotebookLmMode::Enterprise).to_string(),
                );
                if let Some(token) = page_token
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    pairs.append_pair("pageToken", token);
                }
            }
            send_with_retry(|| http.get(url.clone()).headers(headers.clone())).await
        }
        NotebookLmRequest::GetNotebook { notebook_id } => {
            let url = format!("{api_base}/{parent}/{}", notebook_id.trim());
            send_with_retry(|| http.get(&url).headers(headers.clone())).await
        }
        NotebookLmRequest::CreateNotebook { title } => {
            let url = format!("{api_base}/{parent}");
            let body = json!({ "title": title.trim() });
            send_with_retry(|| http.post(&url).headers(headers.clone()).json(&body)).await
        }
        NotebookLmRequest::BatchDeleteNotebooks { notebook_ids } => {
            let url = format!("{api_base}/{parent}:batchDelete");
            let names: Vec<String> = notebook_ids
                .iter()
                .map(|id| format!("{parent}/{}", id.trim()))
                .collect();
            let body = json!({ "names": names });
            send_with_retry(|| http.post(&url).headers(headers.clone()).json(&body)).await
        }
        NotebookLmRequest::ShareNotebook {
            notebook_id,
            entries,
            notify_via_email,
        } => {
            let url = format!("{api_base}/{parent}/{}:share", notebook_id.trim());
            let account_and_roles: Vec<Value> = entries
                .iter()
                .map(|entry| {
                    json!({
                        "email": entry.email.trim(),
                        "role": entry.role.wire_name(),
                    })
                })
                .collect();
            let body = json!({
                "accountAndRoles": account_and_roles,
                "notifyViaEmail": notify_via_email,
            });
            send_with_retry(|| http.post(&url).headers(headers.clone()).json(&body)).await
        }
        NotebookLmRequest::AddDriveSource {
            notebook_id,
            display_name,
            document_id,
            mime_type,
        } => {
            let url = format!(
                "{api_base}/{parent}/{}/sources:batchCreate",
                notebook_id.trim()
            );
            let body = json!({
                "userContents": [{
                    "googleDriveContent": {
                        "documentId": document_id.trim(),
                        "mimeType": mime_type.trim(),
                        "sourceName": display_name.trim(),
                    }
                }]
            });
            send_with_retry(|| http.post(&url).headers(headers.clone()).json(&body)).await
        }
        NotebookLmRequest::AddWebSource {
            notebook_id,
            display_name,
            url,
        } => {
            let endpoint = format!(
                "{api_base}/{parent}/{}/sources:batchCreate",
                notebook_id.trim()
            );
            let body = json!({
                "userContents": [{
                    "webContent": {
                        "url": url.trim(),
                        "sourceName": display_name.trim(),
                    }
                }]
            });
            send_with_retry(|| http.post(&endpoint).headers(headers.clone()).json(&body)).await
        }
        NotebookLmRequest::AddTextSource {
            notebook_id,
            display_name,
            content,
            ..
        } => {
            let endpoint = format!(
                "{api_base}/{parent}/{}/sources:batchCreate",
                notebook_id.trim()
            );
            let body = json!({
                "userContents": [{
                    "textContent": {
                        "sourceName": display_name.trim(),
                        "content": content,
                    }
                }]
            });
            send_with_retry(|| http.post(&endpoint).headers(headers.clone()).json(&body)).await
        }
        NotebookLmRequest::AddYouTubeSource { notebook_id, url } => {
            let endpoint = format!(
                "{api_base}/{parent}/{}/sources:batchCreate",
                notebook_id.trim()
            );
            let body = json!({
                "userContents": [{
                    "videoContent": {
                        "youtubeUrl": url.trim(),
                    }
                }]
            });
            send_with_retry(|| http.post(&endpoint).headers(headers.clone()).json(&body)).await
        }
        NotebookLmRequest::UploadFileSource {
            notebook_id,
            display_name,
            mime_type,
            local_path,
        } => {
            enterprise_upload(
                http,
                &headers,
                upload_base,
                parent,
                notebook_id.trim(),
                display_name.trim(),
                mime_type.trim(),
                local_path,
            )
            .await
        }
        NotebookLmRequest::GetSource {
            notebook_id,
            source_id,
        } => {
            let url = format!(
                "{api_base}/{parent}/{}/sources/{}",
                notebook_id.trim(),
                source_id.trim()
            );
            let value = send_with_retry(|| http.get(&url).headers(headers.clone())).await?;
            Ok(normalize_source_status(value))
        }
        NotebookLmRequest::BatchDeleteSources {
            notebook_id,
            source_ids,
        } => {
            let nb = notebook_id.trim();
            let url = format!("{api_base}/{parent}/{nb}/sources:batchDelete");
            let names: Vec<String> = source_ids
                .iter()
                .map(|sid| format!("{parent}/{nb}/sources/{}", sid.trim()))
                .collect();
            let body = json!({ "names": names });
            send_with_retry(|| http.post(&url).headers(headers.clone()).json(&body)).await
        }
        NotebookLmRequest::CreateAudioOverview {
            notebook_id,
            source_ids,
            episode_focus,
            language_code,
        } => {
            let url = format!("{api_base}/{parent}/{}/audioOverviews", notebook_id.trim());
            let mut body = Map::new();
            let ids: Vec<Value> = source_ids
                .iter()
                .map(String::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(|id| json!({ "id": id }))
                .collect();
            if !ids.is_empty() {
                body.insert("sourceIds".into(), Value::Array(ids));
            }
            if let Some(focus) = episode_focus
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                body.insert("episodeFocus".into(), Value::String(focus.to_owned()));
            }
            if let Some(lang) = language_code
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                body.insert("languageCode".into(), Value::String(lang.to_owned()));
            }
            let payload = Value::Object(body);
            send_with_retry(|| http.post(&url).headers(headers.clone()).json(&payload)).await
        }
        NotebookLmRequest::DeleteAudioOverview {
            notebook_id,
            audio_overview_id,
        } => {
            let url = format!(
                "{api_base}/{parent}/{}/audioOverviews/{}",
                notebook_id.trim(),
                audio_overview_id.trim()
            );
            send_with_retry(|| http.delete(&url).headers(headers.clone())).await
        }
        NotebookLmRequest::InteractSources {
            notebook_id,
            user_query,
        } => {
            let url = format!("{api_base}/{parent}/{}:interactSources", notebook_id.trim());
            let body = json!({ "userQuery": user_query.trim() });
            send_with_retry(|| http.post(&url).headers(headers.clone()).json(&body)).await
        }
        // Core validation already rejects Personal-only requests in Enterprise mode.
        _ => Err(ApiError::Final(NotebookLmError::NotAllowed(
            "That action isn't available in Enterprise NotebookLM mode.".into(),
        ))),
    }
}

struct VerifiedFile {
    file: std::fs::File,
    len: u64,
    mime: String,
}

fn open_verified_upload(local_path: &str, mime_type: &str) -> Result<VerifiedFile, ApiError> {
    validate_upload_mime(mime_type).map_err(ApiError::Final)?;
    if mime_type.chars().any(char::is_control) {
        return Err(ApiError::Final(NotebookLmError::InvalidInput(
            "Invalid file MIME type.".into(),
        )));
    }
    let path = local_path.trim();
    let file = std::fs::File::open(path).map_err(|_| {
        ApiError::Final(NotebookLmError::InvalidInput(
            "Sovra couldn't open that local file. Check that it exists and can be read.".into(),
        ))
    })?;
    let meta = file.metadata().map_err(|_| {
        ApiError::Final(NotebookLmError::InvalidInput(
            "Sovra couldn't inspect that local file.".into(),
        ))
    })?;
    if !meta.is_file() {
        return Err(ApiError::Final(NotebookLmError::InvalidInput(
            "Choose a regular file to upload (folders and special files aren't supported).".into(),
        )));
    }
    if meta.len() > MAX_UPLOAD_BYTES {
        return Err(ApiError::Final(NotebookLmError::InvalidInput(
            "That file is larger than NotebookLM's 200 MiB upload limit.".into(),
        )));
    }
    Ok(VerifiedFile {
        file,
        len: meta.len(),
        mime: mime_type.trim().to_owned(),
    })
}

fn validate_mime_header(mime: &str) -> Result<HeaderValue, ApiError> {
    HeaderValue::from_str(mime).map_err(|_| {
        ApiError::Final(NotebookLmError::InvalidInput(
            "Invalid file MIME type header.".into(),
        ))
    })
}

/// Sanitizes a file display name into a safe single-line ASCII HTTP header value.
fn upload_filename_header(display_name: &str) -> HeaderValue {
    let mut sanitized = String::with_capacity(display_name.len());
    for ch in display_name.chars() {
        if ch.is_ascii() && !ch.is_ascii_control() && !matches!(ch, '/' | '\\' | '"' | ';') {
            sanitized.push(ch);
        } else if ch.is_whitespace() {
            sanitized.push(' ');
        } else if !ch.is_control() {
            sanitized.push('_');
        }
    }
    let trimmed = sanitized.trim();
    let fallback = if trimmed.is_empty() {
        "upload"
    } else {
        trimmed
    };
    HeaderValue::from_str(fallback).unwrap_or_else(|_| HeaderValue::from_static("upload"))
}

fn build_multipart_related(
    metadata_json: &[u8],
    mime_type: &str,
    file_bytes: &[u8],
) -> (String, Vec<u8>) {
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut attempt = 0u32;
    let boundary = loop {
        let candidate = format!("sovra_nlm_{seed:x}_{attempt}");
        let needle = candidate.as_bytes();
        if !contains_bytes(metadata_json, needle) && !contains_bytes(file_bytes, needle) {
            break candidate;
        }
        attempt = attempt.wrapping_add(1);
    };

    let mut body = Vec::with_capacity(metadata_json.len() + file_bytes.len() + 256);
    body.extend_from_slice(b"--");
    body.extend_from_slice(boundary.as_bytes());
    body.extend_from_slice(b"\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n");
    body.extend_from_slice(metadata_json);
    body.extend_from_slice(b"\r\n--");
    body.extend_from_slice(boundary.as_bytes());
    body.extend_from_slice(b"\r\nContent-Type: ");
    body.extend_from_slice(mime_type.as_bytes());
    body.extend_from_slice(b"\r\n\r\n");
    body.extend_from_slice(file_bytes);
    body.extend_from_slice(b"\r\n--");
    body.extend_from_slice(boundary.as_bytes());
    body.extend_from_slice(b"--\r\n");

    let content_type = format!("multipart/related; boundary={boundary}");
    (content_type, body)
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[allow(clippy::too_many_arguments)]
async fn personal_upload(
    http: &reqwest::Client,
    auth_headers: &HeaderMap,
    upload_base: &str,
    allow_test_upload_host: Option<&str>,
    notebook_id: &str,
    display_name: &str,
    mime_type: &str,
    local_path: &str,
) -> Result<Value, ApiError> {
    let mut verified = open_verified_upload(local_path, mime_type)?;
    let mime_header = validate_mime_header(&verified.mime)?;
    let metadata = json!({ "source": { "displayName": display_name } });
    let metadata_bytes = serde_json::to_vec(&metadata).map_err(|_| {
        ApiError::Final(NotebookLmError::Failed(
            "Sovra couldn't prepare that upload.".into(),
        ))
    })?;

    if verified.len <= MULTIPART_THRESHOLD_BYTES {
        let mut bytes = Vec::with_capacity(usize::try_from(verified.len).unwrap_or(0));
        verified.file.read_to_end(&mut bytes).map_err(|_| {
            ApiError::Final(NotebookLmError::Failed(
                "Sovra couldn't read that local file.".into(),
            ))
        })?;
        let (multipart_ct, body) = build_multipart_related(&metadata_bytes, &verified.mime, &bytes);
        let ct_header = HeaderValue::from_str(&multipart_ct).map_err(|_| {
            ApiError::Final(NotebookLmError::Failed(
                "Sovra couldn't prepare that upload.".into(),
            ))
        })?;
        let url =
            format!("{upload_base}/notebooks/{notebook_id}/sources:upload?uploadType=multipart");
        let value = send_with_retry(|| {
            http.post(&url)
                .timeout(UPLOAD_TIMEOUT)
                .headers(auth_headers.clone())
                .header(CONTENT_TYPE, ct_header.clone())
                .body(body.clone())
        })
        .await?;
        return Ok(unwrap_source(value));
    }

    // Resumable upload (> 4 MiB):
    // Step 1 sends Authorization + x-goog-user-project + X-Goog-Upload-* start headers.
    let start_url =
        format!("{upload_base}/notebooks/{notebook_id}/sources:upload?uploadType=resumable");
    let length_header = HeaderValue::from_str(&verified.len.to_string()).map_err(|_| {
        ApiError::Final(NotebookLmError::Failed(
            "Sovra couldn't prepare that upload.".into(),
        ))
    })?;
    let (_start_body, start_headers) = send_with_retry_headers(|| {
        http.post(&start_url)
            .headers(auth_headers.clone())
            .header("X-Goog-Upload-Protocol", "resumable")
            .header("X-Goog-Upload-Command", "start")
            .header("X-Goog-Upload-Header-Content-Type", mime_header.clone())
            .header("X-Goog-Upload-Header-Content-Length", length_header.clone())
            .header(CONTENT_TYPE, "application/json; charset=UTF-8")
            .body(metadata_bytes.clone())
    })
    .await?;

    let upload_url = start_headers
        .get("x-goog-upload-url")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            ApiError::Final(NotebookLmError::Failed(
                "NotebookLM didn't return an upload address for that large file.".into(),
            ))
        })?;
    verify_resumable_upload_url(upload_url, allow_test_upload_host)?;

    // Step 2 MUST NOT send Authorization or x-goog-user-project headers.
    let mut step2_headers = HeaderMap::new();
    step2_headers.insert(
        "X-Goog-Upload-Command",
        HeaderValue::from_static("upload, finalize"),
    );
    step2_headers.insert("X-Goog-Upload-Offset", HeaderValue::from_static("0"));
    step2_headers.insert(CONTENT_TYPE, mime_header);
    step2_headers.insert(CONTENT_LENGTH, HeaderValue::from(verified.len));
    let (value, _) =
        execute_file_upload(http, upload_url, step2_headers, verified.file, verified.len)
            .await
            .into_result()?;
    Ok(unwrap_source(value))
}

#[allow(clippy::too_many_arguments)]
async fn enterprise_upload(
    http: &reqwest::Client,
    auth_headers: &HeaderMap,
    upload_base: &str,
    parent: &str,
    notebook_id: &str,
    display_name: &str,
    mime_type: &str,
    local_path: &str,
) -> Result<Value, ApiError> {
    let verified = open_verified_upload(local_path, mime_type)?;
    let mime_header = validate_mime_header(&verified.mime)?;
    let filename_header = upload_filename_header(display_name);
    let url = format!("{upload_base}/{parent}/{notebook_id}/sources:uploadFile");
    let mut headers = auth_headers.clone();
    headers.insert("X-Goog-Upload-File-Name", filename_header);
    headers.insert("X-Goog-Upload-Protocol", HeaderValue::from_static("raw"));
    headers.insert(CONTENT_TYPE, mime_header);
    headers.insert(CONTENT_LENGTH, HeaderValue::from(verified.len));
    let (value, _) = execute_file_upload(http, &url, headers, verified.file, verified.len)
        .await
        .into_result()?;
    Ok(unwrap_source(value))
}

#[cfg(not(test))]
fn file_stream(
    file: std::fs::File,
) -> impl futures::Stream<Item = Result<Vec<u8>, std::io::Error>> + Send + 'static {
    futures::stream::unfold(file, |mut f| async move {
        let mut buf = vec![0u8; UPLOAD_CHUNK_BYTES];
        match f.read(&mut buf) {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok(buf), f))
            }
            Err(err) => Some((Err(err), f)),
        }
    })
}

pub(super) fn verify_resumable_upload_url(
    raw: &str,
    allow_test_upload_host: Option<&str>,
) -> Result<(), ApiError> {
    let parsed = url::Url::parse(raw).map_err(|_| {
        ApiError::Final(NotebookLmError::Failed(
            "NotebookLM returned an invalid upload address.".into(),
        ))
    })?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ApiError::Final(NotebookLmError::Failed(
            "NotebookLM returned an unsafe upload address.".into(),
        )));
    }
    let Some(host) = parsed.host_str() else {
        return Err(ApiError::Final(NotebookLmError::Failed(
            "NotebookLM returned an invalid upload address.".into(),
        )));
    };
    let lower_host = host.to_ascii_lowercase();
    let is_google_https = parsed.scheme() == "https"
        && (lower_host == "googleapis.com"
            || lower_host.ends_with(".googleapis.com")
            || lower_host.ends_with(".googleusercontent.com"));
    if is_google_https {
        return Ok(());
    }
    if let Some(allowed_base) = allow_test_upload_host
        && let Ok(allowed) = url::Url::parse(allowed_base)
        && parsed.scheme() == allowed.scheme()
        && parsed.host_str() == allowed.host_str()
        && parsed.port_or_known_default() == allowed.port_or_known_default()
    {
        return Ok(());
    }
    Err(ApiError::Final(NotebookLmError::Failed(
        "NotebookLM returned an upload address outside Google's servers.".into(),
    )))
}

fn unwrap_source(value: Value) -> Value {
    match value {
        Value::Object(mut map) => {
            if let Some(source) = map.remove("source")
                && source.is_object()
            {
                return normalize_source_status(source);
            }
            normalize_source_status(Value::Object(map))
        }
        other => other,
    }
}

/// Normalizes source status defensively across both `settings.status`/`settings.failureReason`
/// and optional top-level `status`/`state`/`failureReason`.
fn normalize_source_status(value: Value) -> Value {
    let Value::Object(mut map) = value else {
        return value;
    };
    let settings = map.get("settings").and_then(Value::as_object);
    let status = settings
        .and_then(|s| s.get("status"))
        .and_then(Value::as_str)
        .or_else(|| map.get("status").and_then(Value::as_str))
        .or_else(|| map.get("state").and_then(Value::as_str))
        .map(str::to_owned);
    let failure_reason = settings
        .and_then(|s| s.get("failureReason"))
        .and_then(Value::as_str)
        .or_else(|| map.get("failureReason").and_then(Value::as_str))
        .map(str::to_owned);
    if let Some(status) = status {
        map.entry("status".to_owned())
            .or_insert_with(|| Value::String(status));
    }
    if let Some(reason) = failure_reason {
        map.entry("failureReason".to_owned())
            .or_insert_with(|| Value::String(reason));
    }
    Value::Object(map)
}

fn parse_endpoint(raw: &str) -> Result<url::Url, ApiError> {
    url::Url::parse(raw).map_err(|_| {
        ApiError::Final(NotebookLmError::Failed(
            "Sovra couldn't build the NotebookLM address.".into(),
        ))
    })
}

async fn send_with_retry<F>(build: F) -> Result<Value, ApiError>
where
    F: Fn() -> reqwest::RequestBuilder,
{
    let (value, _) = send_with_retry_headers(build).await?;
    Ok(value)
}

async fn send_with_retry_headers<F>(build: F) -> Result<(Value, HeaderMap), ApiError>
where
    F: Fn() -> reqwest::RequestBuilder,
{
    // Retries happen in `sovra-runtime` (which owns tokio) so `sovra-google` stays
    // strictly thread- and sleep-free per `crates/sovra-google/AGENTS.md`.
    execute_once(build()).await.into_result()
}

impl HttpOutcome {
    fn into_result(self) -> Result<(Value, HeaderMap), ApiError> {
        match self {
            Self::Ok(value, headers) => Ok((value, headers)),
            Self::Unauthorized => Err(ApiError::Unauthorized),
            Self::Final(err) => Err(ApiError::Final(err)),
            Self::RateLimited(limit) => Err(ApiError::Final(NotebookLmError::RateLimited {
                retry_after_secs: limit.retry_after_secs,
                message: limit.message,
            })),
        }
    }
}

#[cfg(not(test))]
async fn execute_file_upload(
    http: &reqwest::Client,
    url: &str,
    headers: HeaderMap,
    file: std::fs::File,
    _len: u64,
) -> HttpOutcome {
    let request = http
        .post(url)
        .timeout(UPLOAD_TIMEOUT)
        .headers(headers)
        .body(reqwest::Body::wrap_stream(file_stream(file)));
    execute_once(request).await
}

#[cfg(test)]
#[allow(clippy::unused_async)]
async fn execute_file_upload(
    _http: &reqwest::Client,
    url: &str,
    headers: HeaderMap,
    mut file: std::fs::File,
    _len: u64,
) -> HttpOutcome {
    let mut body = Vec::new();
    if file.read_to_end(&mut body).is_err() {
        return HttpOutcome::Final(NotebookLmError::Failed(
            "Sovra couldn't read that local file.".into(),
        ));
    }
    let Ok(parsed) = url::Url::parse(url) else {
        return HttpOutcome::Final(NotebookLmError::Failed(
            "Sovra couldn't build the NotebookLM address.".into(),
        ));
    };
    send_test_http("POST", &parsed, &headers, &body)
}

#[cfg(not(test))]
async fn execute_once(request: reqwest::RequestBuilder) -> HttpOutcome {
    let Ok(response) = request.send().await else {
        return HttpOutcome::Final(NotebookLmError::Failed(
            "Sovra couldn't reach NotebookLM. Check your internet connection.".into(),
        ));
    };
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    if !(200..300).contains(&status) {
        let body = collect_capped(response, ERROR_BODY_LIMIT)
            .await
            .unwrap_or_default();
        return classify_error(status, &headers, &body);
    }
    if response
        .content_length()
        .is_some_and(|n| n > JSON_LIMIT as u64)
    {
        return HttpOutcome::Final(NotebookLmError::Failed(
            "NotebookLM sent an answer too large for Sovra to read in one go.".into(),
        ));
    }
    let bytes = match collect_capped(response, JSON_LIMIT).await {
        Ok(bytes) => bytes,
        Err(err) => return HttpOutcome::Final(err),
    };
    parse_success_json(&bytes, headers)
}

#[cfg(test)]
#[allow(clippy::unused_async)]
async fn execute_once(request: reqwest::RequestBuilder) -> HttpOutcome {
    let Ok(built) = request.build() else {
        return HttpOutcome::Final(NotebookLmError::Failed(
            "Sovra couldn't build the NotebookLM request.".into(),
        ));
    };
    let body = built
        .body()
        .and_then(reqwest::Body::as_bytes)
        .unwrap_or(&[]);
    send_test_http(built.method().as_str(), built.url(), built.headers(), body)
}

#[cfg(test)]
fn send_test_http(method: &str, url: &url::Url, headers: &HeaderMap, body: &[u8]) -> HttpOutcome {
    use std::fmt::Write as _;
    use std::io::Write as _;

    let host = url.host_str().unwrap_or("127.0.0.1");
    let port = url.port_or_known_default().unwrap_or(80);
    let Ok(mut stream) = std::net::TcpStream::connect((host, port)) else {
        return HttpOutcome::Final(NotebookLmError::Failed(
            "Sovra couldn't reach NotebookLM. Check your internet connection.".into(),
        ));
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let target = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_owned(),
    };
    let mut head =
        format!("{method} {target} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n");
    let mut has_content_length = false;
    for (name, value) in headers {
        if name == CONTENT_LENGTH {
            has_content_length = true;
        }
        if let Ok(text) = value.to_str() {
            let _ = write!(head, "{name}: {text}\r\n");
        }
    }
    if !has_content_length && !body.is_empty() {
        let _ = write!(head, "content-length: {}\r\n", body.len());
    }
    head.push_str("\r\n");
    if stream.write_all(head.as_bytes()).is_err()
        || (!body.is_empty() && stream.write_all(body).is_err())
        || stream.flush().is_err()
    {
        return HttpOutcome::Final(NotebookLmError::Failed(
            "Sovra couldn't reach NotebookLM. Check your internet connection.".into(),
        ));
    }

    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw);
    let Some(split) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return HttpOutcome::Final(NotebookLmError::Failed(
            "NotebookLM sent an answer Sovra couldn't read.".into(),
        ));
    };
    let head_str = std::str::from_utf8(&raw[..split]).unwrap_or("");
    let mut lines = head_str.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(500);
    let mut resp_headers = HeaderMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && let (Ok(name), Ok(val)) = (
                reqwest::header::HeaderName::from_bytes(k.trim().as_bytes()),
                HeaderValue::from_str(v.trim()),
            )
        {
            resp_headers.insert(name, val);
        }
    }
    let resp_body = &raw[split + 4..];
    if !(200..300).contains(&status) {
        let end = resp_body.len().min(ERROR_BODY_LIMIT);
        return classify_error(status, &resp_headers, &resp_body[..end]);
    }
    if resp_body.len() > JSON_LIMIT {
        return HttpOutcome::Final(NotebookLmError::Failed(
            "NotebookLM sent an answer too large for Sovra to read in one go.".into(),
        ));
    }
    parse_success_json(resp_body, resp_headers)
}

fn parse_success_json(bytes: &[u8], headers: HeaderMap) -> HttpOutcome {
    if bytes.is_empty() {
        return HttpOutcome::Ok(json!({ "ok": true }), headers);
    }
    match serde_json::from_slice::<Value>(bytes) {
        Ok(value) => HttpOutcome::Ok(value, headers),
        Err(_) => HttpOutcome::Final(NotebookLmError::Failed(
            "NotebookLM sent an answer Sovra couldn't read.".into(),
        )),
    }
}

#[cfg(not(test))]
async fn collect_capped(
    response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, NotebookLmError> {
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| {
            NotebookLmError::Failed(
                "Sovra couldn't reach NotebookLM. Check your internet connection.".into(),
            )
        })?;
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(NotebookLmError::Failed(
                "NotebookLM sent an answer too large for Sovra to read in one go.".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn classify_error(status: u16, headers: &HeaderMap, body: &[u8]) -> HttpOutcome {
    let parsed: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let error = &parsed["error"];
    let status_text = error["status"].as_str().unwrap_or_default();
    let message_text = error["message"].as_str().unwrap_or_default();
    let errors_reasons: Vec<&str> = error["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["reason"].as_str())
        .collect();
    let details_reasons: Vec<&str> = error["details"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| d["reason"].as_str())
        .collect();

    let has_reason = |target: &str| {
        status_text == target
            || errors_reasons.contains(&target)
            || details_reasons.contains(&target)
    };
    let contains_reason = |needle: &str| {
        status_text.contains(needle)
            || errors_reasons.iter().any(|r| r.contains(needle))
            || details_reasons.iter().any(|r| r.contains(needle))
    };
    let is_rate_limited = status == 429
        || status_text == "RESOURCE_EXHAUSTED"
        || (status == 403
            && (contains_reason("RateLimit")
                || contains_reason("rateLimit")
                || has_reason("RATE_LIMIT_EXCEEDED")));

    if is_rate_limited {
        let delay = parse_retry_delay(&parsed, headers);
        let retry_after_secs = delay.map(duration_ceil_secs);
        let message = match retry_after_secs {
            Some(secs) if secs > 0 => {
                format!("NotebookLM is busy right now. Wait about {secs} seconds and try again.")
            }
            _ => "NotebookLM is busy right now. Try again in a minute.".into(),
        };
        return HttpOutcome::RateLimited(RetryableRateLimit {
            retry_after_secs,
            message,
        });
    }

    let message_lower = message_text.to_ascii_lowercase();
    tracing::warn!(
        status,
        status_text,
        ?details_reasons,
        ?errors_reasons,
        message_text,
        "notebooklm api error"
    );
    match status {
        401 => HttpOutcome::Unauthorized,
        403 if has_reason("SERVICE_DISABLED")
            || message_lower.contains("has not been used in project")
            || message_lower.contains("api has not been used")
            || message_lower.contains("is disabled") =>
        {
            HttpOutcome::Final(NotebookLmError::Failed(
                "{API_NAME} isn't enabled on Google Cloud project {PROJECT_ID} yet. Enable it in Google Cloud Console, wait a minute, and try again.".into(),
            ))
        }
        403 if has_reason("USER_PROJECT_DENIED")
            || message_lower.contains("does not have required permission to use project") =>
        {
            HttpOutcome::Final(NotebookLmError::Failed(
                "Your Google account doesn't have permission to use Google Cloud project {PROJECT_ID} (needs Service Usage Consumer role). Use a project you own or ask an admin.".into(),
            ))
        }
        403 if has_reason("BILLING_DISABLED")
            || message_lower.contains("billing to be enabled") =>
        {
            HttpOutcome::Final(NotebookLmError::Failed(
                "Billing isn't enabled on Google Cloud project {PROJECT_ID}. Enable billing in Google Cloud Console and try again.".into(),
            ))
        }
        403 if has_reason("WORKSPACE_ACCOUNT_NOT_SUPPORTED")
            || message_text.contains("WORKSPACE_ACCOUNT_NOT_SUPPORTED") =>
        {
            HttpOutcome::Final(NotebookLmError::WorkspaceNotSupported(
                WORKSPACE_UNSUPPORTED_MESSAGE.into(),
            ))
        }
        403 if matches!(
            status_text,
            "PERMISSION_DENIED" | "ACCESS_TOKEN_SCOPE_INSUFFICIENT"
        ) || has_reason("insufficientPermissions")
            || has_reason("ACCESS_TOKEN_SCOPE_INSUFFICIENT") =>
        {
            HttpOutcome::Final(NotebookLmError::NotAllowed(
                "Google hasn't granted Sovra permission for NotebookLM yet. Sign in again and tick the NotebookLM permission box on Google's screen.".into(),
            ))
        }
        403 => HttpOutcome::Final(NotebookLmError::Failed(
            "NotebookLM didn't allow that request.".into(),
        )),
        404 if message_text
            .to_ascii_lowercase()
            .contains("account not found for user") =>
        {
            HttpOutcome::Final(NotebookLmError::AccountNotInitialized(
                ACCOUNT_NOT_INITIALIZED_MESSAGE.into(),
            ))
        }
        404 => HttpOutcome::Final(NotebookLmError::Failed(
            "NotebookLM couldn't find that item.".into(),
        )),
        400 => HttpOutcome::Final(NotebookLmError::Failed(
            "NotebookLM couldn't understand that request. Check the inputs and try again.".into(),
        )),
        _ => HttpOutcome::Final(NotebookLmError::Failed(
            "NotebookLM had a problem. Try again in a minute.".into(),
        )),
    }
}

/// Parses `google.rpc.RetryInfo.retryDelay` (e.g. `"2.5s"`) from the JSON error body,
/// falling back to the `Retry-After` HTTP header (integer seconds).
pub(super) fn parse_retry_delay(parsed: &Value, headers: &HeaderMap) -> Option<Duration> {
    if let Some(details) = parsed["error"]["details"].as_array() {
        for detail in details {
            let kind = detail["@type"].as_str().unwrap_or_default();
            if (kind == "type.googleapis.com/google.rpc.RetryInfo" || kind.ends_with(".RetryInfo"))
                && let Some(raw) = detail["retryDelay"].as_str()
                && let Some(dur) = parse_proto_duration(raw)
            {
                return Some(dur);
            }
        }
    }
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(Duration::from_secs)
}

fn parse_proto_duration(raw: &str) -> Option<Duration> {
    let trimmed = raw.trim();
    let secs_str = trimmed.strip_suffix('s')?.trim();
    if secs_str.starts_with('-') {
        return None;
    }
    let secs: f64 = secs_str.parse().ok()?;
    if !secs.is_finite() || secs < 0.0 {
        return None;
    }
    // Cap absurd server hints at 24h so Duration conversion can never overflow.
    Some(Duration::from_secs_f64(secs.min(86_400.0)))
}

fn duration_ceil_secs(d: Duration) -> u64 {
    if d.subsec_nanos() == 0 {
        d.as_secs()
    } else {
        d.as_secs().saturating_add(1)
    }
}

fn wrap_untrusted(value: Value) -> Value {
    let clipped = clip_json(value, 0);
    match clipped {
        Value::Object(mut map) => {
            map.insert("notice".into(), Value::String(UNTRUSTED.into()));
            Value::Object(map)
        }
        Value::Null => json!({ "ok": true, "notice": UNTRUSTED }),
        other => json!({ "data": other, "notice": UNTRUSTED }),
    }
}

fn clip_json(value: Value, depth: usize) -> Value {
    if depth >= MAX_JSON_DEPTH {
        return Value::Null;
    }
    match value {
        Value::String(text) => Value::String(clip_text(&text, MAX_TEXT_FIELD_CHARS)),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| clip_json(item, depth + 1))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| (k, clip_json(v, depth + 1)))
                .collect(),
        ),
        other => other,
    }
}
