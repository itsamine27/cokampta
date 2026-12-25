use std::collections::BTreeMap;
use std::fs::{File, FileTimes};
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use axum::http::StatusCode;
use base64::Engine;
use coKampta::config::{
    CURRENT_SCHEMA_VERSION, CabinetSpec, CollectiveAccounts, CompanyDossier, ConfigStore,
    Direction, SerializationProfile, VatAccounts, VoucherKind,
};
use coKampta::model::{InvoiceExtraction, VatLine};
use coKampta::money::RoundingMode;
use coKampta::process::router_with_store;
use reqwest::multipart::{Form, Part};
use tokio::net::TcpListener;

struct Server {
    addr: String,
    root: PathBuf,
    _dir: tempfile::TempDir,
}

async fn start_server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path().to_path_buf());
    store.save_cabinet(&CabinetSpec::default()).unwrap();

    let mut expense_accounts = BTreeMap::new();
    expense_accounts.insert(
        CompanyDossier::mapping_key(Direction::Purchase, VoucherKind::FF),
        "607000".into(),
    );
    let dossier = CompanyDossier {
        schema_version: CURRENT_SCHEMA_VERSION,
        dossier_id: "dos_test".into(),
        display_name: "Test Company".into(),
        sage_header_name: "TEST CO".into(),
        fiscal_matricule: "1112223/A/M/000".into(),
        pinned_rule_set_version: None,
        pinned_effective_date: None,
        journal_overrides: BTreeMap::new(),
        piece_overrides: BTreeMap::new(),
        vat_accounts: VatAccounts {
            deductible_19: Some("4366219".into()),
            deductible_13: Some("4366319".into()),
            deductible_7: Some("4366419".into()),
            ..Default::default()
        },
        collective_accounts: CollectiveAccounts {
            supplier_401: Some("401000".into()),
            customer_411: None,
        },
        stamp_duty_account: Some("665400".into()),
        expense_accounts,
        fallback_accounts: BTreeMap::new(),
        auxiliary_policy: Default::default(),
        stamp_policy: Default::default(),
        rounding_mode: RoundingMode::HalfUp,
        serialization_profile: SerializationProfile::default(),
    };
    store.create_dossier(&dossier).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router_with_store(store))
            .await
            .unwrap();
    });
    Server {
        addr: addr.to_string(),
        root: dir.path().to_path_buf(),
        _dir: dir,
    }
}

fn extraction(
    net: &str,
    vat: &str,
    stamp: &str,
    gross: &str,
    rows: Vec<(&str, &str, &str)>,
) -> InvoiceExtraction {
    InvoiceExtraction {
        document_number: Some("CORR-1".into()),
        document_date: Some("2026-05-01".into()),
        supplier_matricule_fiscal: Some("1112223/A/M/000".into()),
        net_total: Some(net.into()),
        vat_total: Some(vat.into()),
        stamp_duty: Some(stamp.into()),
        gross_total: Some(gross.into()),
        vat_breakdown: rows
            .into_iter()
            .map(|(rate, base, amount)| VatLine {
                rate: Some(rate.into()),
                base: Some(base.into()),
                amount: Some(amount.into()),
            })
            .collect(),
        ..Default::default()
    }
}

fn payload(extraction: InvoiceExtraction) -> serde_json::Value {
    serde_json::json!({
        "dossier_id": "dos_test",
        "voucher_kind": "FF",
        "extraction": extraction,
        "source_reference": "correction-test.pdf"
    })
}

async fn export(addr: &str, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let client = reqwest::Client::new();
    let res = client
        .post(format!("http://{addr}/api/pnm/export"))
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = res.status();
    let json = res.json().await.unwrap_or(serde_json::Value::Null);
    (status, json)
}

#[tokio::test]
async fn invoice_image_upload_serves_and_rejects_traversal() {
    let server = start_server().await;
    let client = reqwest::Client::new();

    let png = base64::engine::general_purpose::STANDARD.decode(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Y9Zl1sAAAAASUVORK5CYII=",
    )
    .unwrap();
    let form = Form::new().part(
        "file",
        Part::bytes(png.clone())
            .file_name("invoice.png")
            .mime_str("image/png")
            .unwrap(),
    );
    let res = client
        .post(format!("http://{}/api/invoice/image", server.addr))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body: serde_json::Value = res.json().await.unwrap();
    let url = body["url"].as_str().unwrap();
    assert_eq!(body["kind"], "image");

    let served = client
        .get(format!("http://{}{}", server.addr, url))
        .send()
        .await
        .unwrap();
    assert_eq!(served.status(), StatusCode::OK);
    let content_type = served
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(served.bytes().await.unwrap(), png);
    assert!(content_type.starts_with("image/"));

    let missing = client
        .get(format!(
            "http://{}/api/invoice/image/missing.png",
            server.addr
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    let traversal = client
        .get(format!(
            "http://{}/api/invoice/image/..%2F..%2Fetc%2Fpasswd",
            server.addr
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(traversal.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn main_and_correction_pages_are_served() {
    let server = start_server().await;
    let client = reqwest::Client::new();

    let main = client
        .get(format!("http://{}/", server.addr))
        .send()
        .await
        .unwrap();
    assert_eq!(main.status(), StatusCode::OK);
    assert!(main.text().await.unwrap().contains("Correct invoice"));

    let correction = client
        .get(format!("http://{}/correct", server.addr))
        .send()
        .await
        .unwrap();
    assert_eq!(correction.status(), StatusCode::OK);
    let html = correction.text().await.unwrap();
    assert!(html.contains("Add VAT rate"));
    assert!(html.contains("Recheck and export"));
}

#[tokio::test]
async fn invoice_image_upload_accepts_pdf_and_marks_it() {
    let server = start_server().await;
    let client = reqwest::Client::new();

    let form = Form::new().part(
        "file",
        Part::bytes(b"%PDF-1.4\n% test image".to_vec())
            .file_name("invoice.pdf")
            .mime_str("application/pdf")
            .unwrap(),
    );
    let res = client
        .post(format!("http://{}/api/invoice/image", server.addr))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body: serde_json::Value = res.json().await.unwrap();
    assert_eq!(body["kind"], "pdf");
    let url = body["url"].as_str().unwrap();

    let served = client
        .get(format!("http://{}{}", server.addr, url))
        .send()
        .await
        .unwrap();
    assert_eq!(served.status(), StatusCode::OK);
    assert!(
        served
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("pdf")
    );
}

#[tokio::test]
async fn invoice_image_upload_rejects_unsupported_types() {
    let server = start_server().await;
    let client = reqwest::Client::new();

    let form = Form::new().part(
        "file",
        Part::bytes(b"not an image".to_vec())
            .file_name("invoice.txt")
            .mime_str("text/plain")
            .unwrap(),
    );
    let res = client
        .post(format!("http://{}/api/invoice/image", server.addr))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn image_upload_cleans_up_stale_images_but_keeps_the_new_one() {
    let server = start_server().await;
    let client = reqwest::Client::new();

    let images = server.root.join("images");
    std::fs::create_dir_all(&images).unwrap();
    let stale = images.join("img-stale.png");
    std::fs::write(&stale, b"stale").unwrap();
    let old_time = UNIX_EPOCH + Duration::from_secs(8 * 24 * 60 * 60);
    File::options()
        .write(true)
        .open(&stale)
        .unwrap()
        .set_times(FileTimes::new().set_modified(old_time))
        .unwrap();

    let png = base64::engine::general_purpose::STANDARD.decode(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Y9Zl1sAAAAASUVORK5CYII=",
    )
    .unwrap();
    let form = Form::new().part(
        "file",
        Part::bytes(png)
            .file_name("new.png")
            .mime_str("image/png")
            .unwrap(),
    );
    let res = client
        .post(format!("http://{}/api/invoice/image", server.addr))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body: serde_json::Value = res.json().await.unwrap();
    let url = body["url"].as_str().unwrap();
    let name = url.rsplit('/').next().unwrap();

    assert!(!stale.exists(), "stale image should be cleaned up");
    assert!(images.join(name).exists(), "new image should be kept");
}

#[tokio::test]
async fn correction_submit_uses_existing_export_and_writes_log_only_when_blocked() {
    let server = start_server().await;

    let ok = export(
        &server.addr,
        payload(extraction(
            "100.000",
            "19.000",
            "1.000",
            "120.000",
            vec![("19", "100.000", "19.000")],
        )),
    )
    .await;
    assert_eq!(ok.0, StatusCode::OK);
    assert_eq!(ok.1["status"], "sandbox_only");
    assert!(ok.1["artifacts"]["pnm_path"].is_string());
    assert!(ok.1["artifacts"]["treatment_log_path"].is_string());

    let blocked = export(
        &server.addr,
        payload(extraction(
            "100.000",
            "19.000",
            "1.000",
            "121.000",
            vec![("19", "100.000", "19.000")],
        )),
    )
    .await;
    assert_eq!(blocked.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(blocked.1["status"], "blocked");
    assert!(blocked.1["artifacts"]["pnm_path"].is_null());
    assert!(blocked.1["artifacts"]["treatment_log_path"].is_string());
}
