use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Multipart, Path, State},
    http::StatusCode,
    response::{Html, IntoResponse},
    routing::{get, post},
};
use std::process::Stdio;
use tempfile::tempdir;
use tokio::process::Command;

use crate::{
    config::{CabinetSpec, CompanyDossier, ConfigStore, StoreError},
    model::ApiError,
    ollama::{call_ollama, encode_image},
    pnm::{ExportRequest, ExportStatus, export_pnm},
};

pub fn router() -> Router {
    router_with_store(ConfigStore::default_app_data())
}

pub fn router_with_store(store: ConfigStore) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/api/extract", post(extract))
        .route("/api/schema", get(schema))
        .route("/api/config/status", get(config_status))
        .route("/api/cabinet", get(get_cabinet).put(put_cabinet))
        .route("/api/dossiers", get(list_dossiers).post(create_dossier))
        .route("/api/dossiers/:id", get(get_dossier).put(update_dossier))
        .route("/api/pnm/export", post(pnm_export))
        .with_state(store)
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

fn store_error_response(err: StoreError) -> axum::response::Response {
    let status = match &err {
        StoreError::NotFound(_) => StatusCode::NOT_FOUND,
        StoreError::Conflict(_) => StatusCode::CONFLICT,
        StoreError::Validation(_) => StatusCode::UNPROCESSABLE_ENTITY,
        StoreError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (
        status,
        Json(ApiError {
            error: err.to_string(),
        }),
    )
        .into_response()
}

async fn config_status(State(store): State<ConfigStore>) -> Json<serde_json::Value> {
    Json(serde_json::to_value(store.status()).unwrap_or_default())
}

async fn get_cabinet(State(store): State<ConfigStore>) -> impl IntoResponse {
    match store.load_cabinet() {
        Ok(cabinet) => (StatusCode::OK, Json(cabinet)).into_response(),
        Err(err) => store_error_response(err),
    }
}

async fn put_cabinet(
    State(store): State<ConfigStore>,
    Json(cabinet): Json<CabinetSpec>,
) -> impl IntoResponse {
    match store.save_cabinet(&cabinet) {
        Ok(()) => (StatusCode::OK, Json(cabinet)).into_response(),
        Err(err) => store_error_response(err),
    }
}

async fn list_dossiers(State(store): State<ConfigStore>) -> impl IntoResponse {
    match store.list_dossiers() {
        Ok(dossiers) => (StatusCode::OK, Json(dossiers)).into_response(),
        Err(err) => store_error_response(err),
    }
}

async fn create_dossier(
    State(store): State<ConfigStore>,
    Json(dossier): Json<CompanyDossier>,
) -> impl IntoResponse {
    match store.create_dossier(&dossier) {
        Ok(()) => (StatusCode::CREATED, Json(dossier)).into_response(),
        Err(err) => store_error_response(err),
    }
}

async fn get_dossier(
    State(store): State<ConfigStore>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match store.get_dossier(&id) {
        Ok(dossier) => (StatusCode::OK, Json(dossier)).into_response(),
        Err(err) => store_error_response(err),
    }
}

async fn update_dossier(
    State(store): State<ConfigStore>,
    Path(id): Path<String>,
    Json(dossier): Json<CompanyDossier>,
) -> impl IntoResponse {
    match store.update_dossier(&id, &dossier) {
        Ok(()) => (StatusCode::OK, Json(dossier)).into_response(),
        Err(err) => store_error_response(err),
    }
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
