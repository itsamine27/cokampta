use std::collections::BTreeMap;

use axum::http::StatusCode;
use coKampta::config::{
    CURRENT_SCHEMA_VERSION, CabinetSpec, CollectiveAccounts, CompanyDossier, Direction,
    SerializationProfile, VatAccounts, VoucherKind,
};
use coKampta::model::{InvoiceExtraction, VatLine};
use coKampta::money::RoundingMode;
use coKampta::pnm::{ExportRequest, ExportStatus};
use coKampta::process::router;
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
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router()).await.unwrap();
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
