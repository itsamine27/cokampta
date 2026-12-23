use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Multipart},
    http::StatusCode,
    response::{Html, IntoResponse},
    routing::{get, post},
};
use std::process::Stdio;
use tempfile::tempdir;
use tokio::process::Command;

use crate::{
    model::ApiError,
    ollama::{call_ollama, encode_image},
    pnm::{ExportRequest, ExportStatus, export_pnm},
};

pub fn router() -> Router {
    Router::new()
        .route("/", get(index))
        .route("/api/extract", post(extract))
        .route("/api/schema", get(schema))
        .route("/api/pnm/export", post(pnm_export))
        .layer(DefaultBodyLimit::max(50 * 1024 * 1024))
}

async fn index() -> Html<&'static str> {
    Html(include_str!("index.html"))
}

async fn schema() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "title": "InvoiceExtraction",
        "requiredReview": ["documentNumber", "documentDate", "supplierMatriculeFiscal", "netTotal", "vatTotal", "grossTotal"],
        "pnmStatus": "sandbox_only: 138-character PNM orchestration active; ready_to_import is disabled until verified_138_profile=true with a sanitized Tunisia 138 fixture.",
        "pnmStatuses": ["blocked", "sandbox_only", "ready_to_import"],
        "document": {
            "documentType": "string|null",
            "documentNumber": "string|null",
            "documentDate": "string|null",
            "dueDate": "string|null",
            "currency": "string|null"
        },
        "supplier": {
            "supplierName": "string|null",
            "supplierMatriculeFiscal": "string|null"
        },
        "totals": {
            "netTotal": "string|null",
            "vatTotal": "string|null",
            "stampDuty": "string|null",
            "grossTotal": "string|null"
        },
        "invoiceLines": "Not extracted"
    }))
}

async fn pnm_export(Json(req): Json<ExportRequest>) -> impl IntoResponse {
    let result = export_pnm(&req);
    let status_code = if result.status == ExportStatus::Blocked {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };
    (status_code, Json(result))
}

async fn extract(mut multipart: Multipart) -> impl IntoResponse {
    let mut uploaded = None;
    let mut filename = String::new();

    while let Ok(Some(field)) = multipart.next_field().await {
        filename = field.file_name().unwrap_or("upload").to_string();
        if let Ok(bytes) = field.bytes().await {
            uploaded = Some(bytes.to_vec());
        }
    }

    let Some(bytes) = uploaded else {
        return (
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                error: "No file uploaded".into(),
            }),
        )
            .into_response();
    };

    let images = if filename.to_lowercase().ends_with(".pdf") {
        match render_pdf(&bytes).await {
            Ok(images) => images,
            Err(error) => {
                return (StatusCode::BAD_REQUEST, Json(ApiError { error })).into_response();
            }
        }
    } else {
        vec![encode_image(&bytes)]
    };

    match call_ollama(images).await {
        Ok(result) => (StatusCode::OK, Json(result)).into_response(),
        Err(error) => (StatusCode::BAD_GATEWAY, Json(ApiError { error })).into_response(),
    }
}

async fn render_pdf(bytes: &[u8]) -> Result<Vec<String>, String> {
    let dir = tempdir().map_err(|error| error.to_string())?;
    let pdf_path = dir.path().join("invoice.pdf");
    std::fs::write(&pdf_path, bytes).map_err(|error| error.to_string())?;
    let output = dir.path().join("page");
    let status = Command::new("pdftoppm")
        .args(["-jpeg", "-r", "300"])
        .arg(&pdf_path)
        .arg(&output)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .status()
        .await
        .map_err(|error| format!("Unable to run pdftoppm: {error}"))?;

    if !status.success() {
        return Err("pdftoppm failed; verify the PDF and install poppler-utils".into());
    }

    let mut entries = Vec::new();
    for entry in std::fs::read_dir(dir.path()).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        if path.extension().and_then(|value| value.to_str()) == Some("jpg") {
            entries.push(path);
        }
    }
    entries.sort();

    if entries.is_empty() {
        return Err("PDF rendering produced no pages".into());
    }

    let mut images = Vec::new();
    for path in entries {
        let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
        images.push(encode_image(&bytes));
    }
    Ok(images)
}
