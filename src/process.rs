use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Multipart, Path, State},
    http::StatusCode,
    http::header,
    response::{Html, IntoResponse},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use std::process::Stdio;
use tempfile::tempdir;
use tokio::process::Command;

use crate::{
    config::{
        CabinetSpec, CompanyDossier, ConfigStatus, ConfigStore, EntryType, StoreError, VoucherKind,
    },
    image_store,
    model::{ApiError, InvoiceExtraction},
    ollama::{call_ollama, encode_image},
    pnm::{
        ApprovalRecord, AuxiliaryScheduleLine, ExportRequest, ExportResult, ExportStatus,
        WrittenArtifacts, export_pnm, write_export_artifacts,
    },
};

pub fn router() -> Router {
    router_with_store(ConfigStore::default_app_data())
}

pub fn router_with_store(store: ConfigStore) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/correct", get(correction_page))
        .route("/api/extract", post(extract))
        .route("/api/schema", get(schema))
        .route("/api/config/status", get(config_status))
        .route("/api/invoice/image", post(upload_image))
        .route("/api/invoice/image/:id", get(get_image))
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

async fn correction_page() -> Html<&'static str> {
    Html(include_str!("correction.html"))
}

fn image_error(status: StatusCode, message: String) -> axum::response::Response {
    (status, Json(ApiError { error: message })).into_response()
}

async fn upload_image(
    State(store): State<ConfigStore>,
    mut multipart: Multipart,
) -> impl IntoResponse {
    let mut uploaded = None;
    while let Ok(Some(field)) = multipart.next_field().await {
        if field.file_name().is_some() {
            let filename = field.file_name().unwrap_or_default().to_string();
            let content_type = field.content_type().unwrap_or("").to_string();
            match field.bytes().await {
                Ok(bytes) => {
                    uploaded = Some((filename, content_type, bytes));
                    break;
                }
                Err(error) => {
                    return image_error(
                        StatusCode::BAD_REQUEST,
                        format!("unable to read upload: {error}"),
                    );
                }
            }
        }
    }

    let Some((filename, content_type, bytes)) = uploaded else {
        return image_error(StatusCode::BAD_REQUEST, "No file uploaded".into());
    };

    match image_store::store_image(store.root(), &bytes, &filename, &content_type) {
        Ok(image) => {
            image_store::cleanup_images(store.root(), Some(&image.name), 7 * 24 * 60 * 60);
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "url": image.url,
                    "kind": image.kind,
                })),
            )
                .into_response()
        }
        Err(error) => image_error(StatusCode::BAD_REQUEST, error),
    }
}

async fn get_image(State(store): State<ConfigStore>, Path(id): Path<String>) -> impl IntoResponse {
    match image_store::load_image(store.root(), &id) {
        Some((bytes, mime)) => ([(header::CONTENT_TYPE, mime)], bytes).into_response(),
        None => image_error(StatusCode::NOT_FOUND, "Image not found".into()),
    }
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

async fn config_status(State(store): State<ConfigStore>) -> Json<ConfigStatus> {
    Json(store.status())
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

#[derive(Debug, Clone, Deserialize)]
pub struct PersistedExportRequest {
    pub dossier_id: String,
    pub voucher_kind: VoucherKind,
    pub extraction: InvoiceExtraction,
    pub source_reference: String,
    #[serde(default)]
    pub manual_stamp_override: Option<String>,
    #[serde(default)]
    pub manual_stamp_reason: Option<String>,
    #[serde(default)]
    pub payment_mode: Option<char>,
    #[serde(default)]
    pub entry_type_override: Option<EntryType>,
    #[serde(default)]
    pub auxiliary_account: Option<String>,
    #[serde(default)]
    pub schedule_lines: Vec<AuxiliaryScheduleLine>,
    #[serde(default)]
    pub approvals: Vec<ApprovalRecord>,
    #[serde(default)]
    pub attempt_id: Option<String>,
    #[serde(default)]
    pub evaluation_date: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum PnmExportInput {
    Persisted(PersistedExportRequest),
    Inline(ExportRequest),
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportHttpResponse {
    #[serde(flatten)]
    pub result: ExportResult,
    pub artifacts: WrittenArtifacts,
}

fn resolve_persisted_request(
    store: &ConfigStore,
    input: PersistedExportRequest,
) -> Result<ExportRequest, StoreError> {
    let cabinet = store.load_cabinet()?;
    let all_dossiers = store.list_dossiers()?;
    let Some(pos) = all_dossiers
        .iter()
        .position(|d| d.dossier_id == input.dossier_id)
    else {
        return Err(StoreError::NotFound(format!(
            "dossier '{}' not found",
            input.dossier_id
        )));
    };
    let mut known_dossiers = all_dossiers;
    let dossier = known_dossiers.remove(pos);

    Ok(ExportRequest {
        cabinet,
        dossier,
        known_dossiers,
        voucher_kind: input.voucher_kind,
        extraction: input.extraction,
        source_reference: input.source_reference,
        manual_stamp_override: input.manual_stamp_override,
        manual_stamp_reason: input.manual_stamp_reason,
        payment_mode: input.payment_mode,
        entry_type_override: input.entry_type_override,
        auxiliary_account: input.auxiliary_account,
        schedule_lines: input.schedule_lines,
        approvals: input.approvals,
        attempt_id: input.attempt_id,
        evaluation_date: input.evaluation_date,
    })
}

async fn pnm_export(
    State(store): State<ConfigStore>,
    Json(input): Json<PnmExportInput>,
) -> impl IntoResponse {
    let req = match input {
        PnmExportInput::Persisted(persisted) => match resolve_persisted_request(&store, persisted) {
            Ok(req) => req,
            Err(err) => return store_error_response(err),
        },
        PnmExportInput::Inline(req) => req,
    };

    let result = export_pnm(&req);
    let artifacts = match write_export_artifacts(&result, &store.exports_dir()) {
        Ok(a) => a,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ApiError { error: err }),
            )
                .into_response();
        }
    };

    let status_code = if result.status == ExportStatus::Blocked {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };
    (status_code, Json(ExportHttpResponse { result, artifacts })).into_response()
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
