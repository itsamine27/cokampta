use std::collections::BTreeMap;

use axum::http::StatusCode;
use coKampta::config::{
    CURRENT_SCHEMA_VERSION, CabinetSpec, CollectiveAccounts, CompanyDossier, ConfigStore,
    Direction, SerializationProfile, VatAccounts, VoucherKind,
};
use coKampta::model::{InvoiceExtraction, VatLine};
use coKampta::money::RoundingMode;
use coKampta::pnm::{ExportRequest, ExportStatus};
use coKampta::process::router_with_store;
use coKampta::sha256::sha256_hex;
use tokio::net::TcpListener;

fn sample_request() -> ExportRequest {
    let mut expense_accounts = BTreeMap::new();
    expense_accounts.insert(
        CompanyDossier::mapping_key(Direction::Purchase, VoucherKind::FF),
        "607000".into(),
    );

    ExportRequest {
        cabinet: CabinetSpec::default(),
        dossier: CompanyDossier {
            schema_version: CURRENT_SCHEMA_VERSION,
            dossier_id: "dos_http".into(),
            display_name: "HTTP Test Company".into(),
            sage_header_name: "HTTP TEST CO".into(),
            fiscal_matricule: "1112223/A/M/000".into(),
            pinned_rule_set_version: None,
            pinned_effective_date: None,
            journal_overrides: BTreeMap::new(),
            piece_overrides: BTreeMap::new(),
            vat_accounts: VatAccounts {
                deductible_19: Some("4366219".into()),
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
        },
        known_dossiers: vec![],
        voucher_kind: VoucherKind::FF,
        extraction: InvoiceExtraction {
            document_number: Some("FA-HTTP-1".into()),
            document_date: Some("2026-05-01".into()),
            supplier_matricule_fiscal: Some("9998887/B/M/000".into()),
            net_total: Some("100.000".into()),
            vat_total: Some("19.000".into()),
            stamp_duty: Some("1.000".into()),
            gross_total: Some("120.000".into()),
            vat_breakdown: vec![VatLine {
                rate: Some("19".into()),
                base: Some("100.000".into()),
                amount: Some("19.000".into()),
            }],
            ..Default::default()
        },
        source_reference: "http-scan.pdf".into(),
        manual_stamp_override: None,
        manual_stamp_reason: None,
        payment_mode: None,
        entry_type_override: None,
        auxiliary_account: None,
        schedule_lines: vec![],
        approvals: vec![],
        attempt_id: Some("http-attempt-1".into()),
        evaluation_date: None,
    }
}

#[tokio::test]
async fn schema_and_pnm_export_endpoints_expose_status_and_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path().to_path_buf());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router_with_store(store)).await.unwrap();
    });

    let client = reqwest::Client::new();

    // GET /api/schema exposes sandbox_only status
    let schema_res = client
        .get(format!("http://{addr}/api/schema"))
        .send()
        .await
        .unwrap();
    assert_eq!(schema_res.status(), StatusCode::OK);
    let schema_json: serde_json::Value = schema_res.json().await.unwrap();
    assert!(
        schema_json["pnmStatus"]
            .as_str()
            .unwrap()
            .contains("sandbox_only")
    );

    // POST /api/pnm/export returns 200 sandbox_only for valid unverified request
    let req = sample_request();
    let ok_res = client
        .post(format!("http://{addr}/api/pnm/export"))
        .json(&req)
        .send()
        .await
        .unwrap();
    assert_eq!(ok_res.status(), StatusCode::OK);
    let ok_body: serde_json::Value = ok_res.json().await.unwrap();
    assert_eq!(ok_body["status"], "sandbox_only");
    assert_eq!(ok_body["attempt_id"], "http-attempt-1");

    // POST /api/pnm/export returns 422 blocked when header contains CRLF
    let mut bad_req = sample_request();
    bad_req.dossier.sage_header_name = "BAD\nNAME".into();
    let bad_res = client
        .post(format!("http://{addr}/api/pnm/export"))
        .json(&bad_req)
        .send()
        .await
        .unwrap();
    assert_eq!(bad_res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bad_body: serde_json::Value = bad_res.json().await.unwrap();
    assert_eq!(bad_body["status"], serde_json::to_value(ExportStatus::Blocked).unwrap());
}

#[tokio::test]
async fn config_cabinet_dossier_and_ui_routes_work_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path().to_path_buf());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router_with_store(store)).await.unwrap();
    });

    let client = reqwest::Client::new();

    // UI explicitly displays sandbox_only status and sandbox export trigger
    let html = client
        .get(format!("http://{addr}/"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(html.contains("sandbox_only"));
    assert!(html.contains("Run Sandbox Export"));
    assert!(html.contains("compatibility is not claimed"));

    // Status before setup
    let status: serde_json::Value = client
        .get(format!("http://{addr}/api/config/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["pnm_capability"], "sandbox_only");
    assert_eq!(status["cabinet_loaded"], false);

    // Save and reload cabinet
    let cabinet = CabinetSpec::default();
    let put_res = client
        .put(format!("http://{addr}/api/cabinet"))
        .json(&cabinet)
        .send()
        .await
        .unwrap();
    assert_eq!(put_res.status(), StatusCode::OK);

    // Create, list, get, update dossier
    let mut dossier = sample_request().dossier;
    let create_res = client
        .post(format!("http://{addr}/api/dossiers"))
        .json(&dossier)
        .send()
        .await
        .unwrap();
    assert_eq!(create_res.status(), StatusCode::CREATED);

    let list: Vec<serde_json::Value> = client
        .get(format!("http://{addr}/api/dossiers"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list.len(), 1);

    dossier.sage_header_name = "HTTP TEST UPDATED".into();
    let upd_res = client
        .put(format!("http://{addr}/api/dossiers/dos_http"))
        .json(&dossier)
        .send()
        .await
        .unwrap();
    assert_eq!(upd_res.status(), StatusCode::OK);

    let fetched: serde_json::Value = client
        .get(format!("http://{addr}/api/dossiers/dos_http"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fetched["sage_header_name"], "HTTP TEST UPDATED");

    // Reject invalid header via API
    dossier.dossier_id = "dos_bad".into();
    dossier.sage_header_name = "BAD\r\nHDR".into();
    let bad_create = client
        .post(format!("http://{addr}/api/dossiers"))
        .json(&dossier)
        .send()
        .await
        .unwrap();
    assert_eq!(bad_create.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Persisted export resolves cabinet.json + dossier_id and writes correlated artifacts
    let persisted_payload = serde_json::json!({
        "dossier_id": "dos_http",
        "voucher_kind": "FF",
        "extraction": sample_request().extraction,
        "source_reference": "persisted-scan.pdf",
        "attempt_id": "persisted-attempt-1"
    });
    let exp_res = client
        .post(format!("http://{addr}/api/pnm/export"))
        .json(&persisted_payload)
        .send()
        .await
        .unwrap();
    assert_eq!(exp_res.status(), StatusCode::OK);
    let exp_body: serde_json::Value = exp_res.json().await.unwrap();
    assert_eq!(exp_body["status"], "sandbox_only");
    let pnm_path = exp_body["artifacts"]["pnm_path"].as_str().unwrap();
    let log_path = exp_body["artifacts"]["treatment_log_path"].as_str().unwrap();
    let disk_pnm = std::fs::read(pnm_path).unwrap();
    assert_eq!(sha256_hex(&disk_pnm), exp_body["pnm_sha256"].as_str().unwrap());
    assert!(std::path::Path::new(log_path).exists());

    // Missing dossier returns 404
    let missing_payload = serde_json::json!({
        "dossier_id": "dos_missing",
        "voucher_kind": "FF",
        "extraction": sample_request().extraction,
        "source_reference": "missing.pdf"
    });
    let missing_res = client
        .post(format!("http://{addr}/api/pnm/export"))
        .json(&missing_payload)
        .send()
        .await
        .unwrap();
    assert_eq!(missing_res.status(), StatusCode::NOT_FOUND);

    // Blocked persisted export returns 422, writes treatment log, and omits .pnm
    let mut unbalanced = sample_request().extraction;
    unbalanced.gross_total = Some("120.001".into());
    let blocked_payload = serde_json::json!({
        "dossier_id": "dos_http",
        "voucher_kind": "FF",
        "extraction": unbalanced,
        "source_reference": "unbalanced.pdf",
        "attempt_id": "persisted-blocked-1"
    });
    let blocked_res = client
        .post(format!("http://{addr}/api/pnm/export"))
        .json(&blocked_payload)
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let blocked_body: serde_json::Value = blocked_res.json().await.unwrap();
    assert_eq!(blocked_body["status"], "blocked");
    assert!(blocked_body["artifacts"]["pnm_path"].is_null());
    assert!(std::path::Path::new(blocked_body["artifacts"]["treatment_log_path"].as_str().unwrap()).exists());
}

#[tokio::test]
async fn real_ocr_sample_posts_to_pnm_export_prints_pnm() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path().to_path_buf());
    store.save_cabinet(&CabinetSpec::default()).unwrap();

    let mut dossier = sample_request().dossier;
    dossier.dossier_id = "dos_sample".into();
    dossier.vat_accounts.deductible_7 = Some("4366207".into());
    store.create_dossier(&dossier).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router_with_store(store)).await.unwrap();
    });

    let extraction = serde_json::json!({
        "documentType": "Bon de Livraison/Facture",
        "documentNumber": "FAC-24M01LIV-404110",
        "documentDate": "17/10/2024",
        "dueDate": null,
        "currency": "TND",
        "supplierName": "MYTEK INFORMATIQUE",
        "supplierMatriculeFiscal": "1184751K/B/E/002",
        "netTotal": "1 411,202",
        "vatTotal": "112,298",
        "stampDuty": "0,000",
        "grossTotal": "1 523,500",
        "vatBreakdown": [
            {
                "rate": "19",
                "base": "113,193",
                "amount": "21,507"
            },
            {
                "rate": "7",
                "base": "129,009",
                "amount": "90,791"
            }
        ],
        "source": {
            "pages": [
                {
                    "page": 1,
                    "note": "..."
                }
            ]
        },
        "warnings": [
            "Le Client reconnaît avoir reçu la marchandise et qu'elle est conforme aux normes usuelles.",
            "La quantité de marchandise figurant sur la facture est conforme aux quantités figurant sur les bons de livraison",
            "La marchandise reste la propriété de la société jusqu'au règlement total, en cas de non paiement d'une échéance.",
            "Toutes les autres exigibles",
            "Les frais seront comptés à dater de l'impayé avant même qu'ils soient protestés. Tout différent sera de la compétence",
            "Des tribunaux de Tunis.",
            "Les frais de poursuite, le débiteur supporterait outre les frais, les honoraires de l'avocat soit 200DT par instance devant la",
            "Cour de cassation de 300DT",
            "Tout le tribunal d'instance et de 350DT devant la cour d'appel. Tout retard de paiement donnera lieu à des intérêts",
            "Conventionnels de 16%",
            "L'annulation de cette facture éliminera toute contestation du tiré."
        ]
    });

    let payload = serde_json::json!({
        "dossier_id": "dos_sample",
        "voucher_kind": "FF",
        "extraction": extraction,
        "source_reference": "mytek-sample.pdf",
        "attempt_id": "sample-mytek-1"
    });

    let client = reqwest::Client::new();
    let res = client
        .post(format!("http://{addr}/api/pnm/export"))
        .json(&payload)
        .send()
        .await
        .unwrap();

    let status = res.status();
    let body: serde_json::Value = res.json().await.unwrap();

    assert!(
        status.is_success(),
        "expected 2xx export response, got {status}: {body:#}"
    );
    assert_ne!(
        body["status"], "blocked",
        "export was blocked: {:#}",
        body["treatment_log"]
    );

    let pnm_path = body["artifacts"]["pnm_path"]
        .as_str()
        .expect("missing artifacts.pnm_path in response");
    let pnm_content = std::fs::read_to_string(pnm_path).unwrap();

    println!("=== PNM ({pnm_path}) ===\n{pnm_content}");

    let log_path = body["artifacts"]["treatment_log_path"]
        .as_str()
        .expect("missing artifacts.treatment_log_path");
    assert!(std::path::Path::new(log_path).exists());
}