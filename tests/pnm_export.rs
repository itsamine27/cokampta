use std::collections::BTreeMap;

use coKampta::config::{
    CURRENT_SCHEMA_VERSION, CabinetSpec, CodePage, CollectiveAccounts, CompanyDossier, Direction,
    EntryType, LineEnding, RuleStatus, SerializationProfile, StampPolicy, TunisiaRule, VatAccounts,
    VoucherKind,
};
use coKampta::model::{InvoiceExtraction, VatLine};
use coKampta::money::{Decimal, PaddingFormat, RoundingMode, SignFormat};
use coKampta::pnm::{
    ApprovalRecord, AuxiliaryScheduleLine, DossierSelectionState, ExportRequest, ExportStatus,
    GateName, GateOutcome, SupplierMatchState, TimbreSource, export_pnm, write_export_artifacts,
};
use coKampta::sha256::sha256_hex;

fn base_cabinet() -> CabinetSpec {
    let mut cab = CabinetSpec::default();
    cab.reference_rules.push(TunisiaRule {
        rule_id: "tn_timbre_2025".into(),
        rule_set_version: "2025.1".into(),
        kind: "stamp_duty".into(),
        jurisdiction: "TN".into(),
        status: RuleStatus::Approved,
        effective_from: "2025-01-01".into(),
        effective_to: Some("2026-12-31".into()),
        value: "1.000".into(),
        source_reference: "LF 2025 - Loi de Finances TN (placeholder sanitized ref)".into(),
        eligible_voucher_kinds: vec![VoucherKind::FF, VoucherKind::FC],
    });
    cab
}

fn base_dossier() -> CompanyDossier {
    let mut expense_accounts = BTreeMap::new();
    expense_accounts.insert(
        CompanyDossier::mapping_key(Direction::Purchase, VoucherKind::FF),
        "607000".into(),
    );
    expense_accounts.insert(
        CompanyDossier::mapping_key(Direction::Purchase, VoucherKind::AF),
        "607000".into(),
    );
    expense_accounts.insert(
        CompanyDossier::mapping_key(Direction::Sale, VoucherKind::FC),
        "701000".into(),
    );
    expense_accounts.insert(
        CompanyDossier::mapping_key(Direction::Sale, VoucherKind::AC),
        "701000".into(),
    );

    CompanyDossier {
        schema_version: CURRENT_SCHEMA_VERSION,
        dossier_id: "dos_alpha".into(),
        display_name: "Société Alpha Distribution Méditerranée SARL".into(),
        sage_header_name: "ALPHA DISTRIB SARL".into(),
        fiscal_matricule: "1234567/A/M/000".into(),
        pinned_rule_set_version: Some("2025.1".into()),
        pinned_effective_date: None,
        journal_overrides: BTreeMap::new(),
        piece_overrides: BTreeMap::new(),
        vat_accounts: VatAccounts {
            deductible_19: Some("4366219".into()),
            deductible_13: Some("4366213".into()),
            deductible_7: Some("4366207".into()),
            collected_19: Some("4367119".into()),
            collected_13: Some("4367113".into()),
            collected_7: Some("4367107".into()),
        },
        collective_accounts: CollectiveAccounts {
            supplier_401: Some("401000".into()),
            customer_411: Some("411000".into()),
        },
        stamp_duty_account: Some("665400".into()),
        expense_accounts,
        fallback_accounts: BTreeMap::new(),
        auxiliary_policy: Default::default(),
        stamp_policy: StampPolicy {
            override_amount: None,
            override_reason: None,
            eligible_voucher_kinds: vec![VoucherKind::FF, VoucherKind::FC],
        },
        rounding_mode: RoundingMode::HalfUp,
        serialization_profile: SerializationProfile::default(), // verified_138_profile = false
    }
}

fn purchase_extraction_19() -> InvoiceExtraction {
    InvoiceExtraction {
        document_type: Some("FF".into()),
        document_number: Some("FA-2026-001".into()),
        document_date: Some("2026-03-15".into()),
        due_date: Some("2026-04-15".into()),
        currency: Some("TND".into()),
        supplier_name: Some("Fournisseur Sanitized SARL".into()),
        supplier_matricule_fiscal: Some("9876543/B/M/000".into()),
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
    }
}

fn base_request() -> ExportRequest {
    ExportRequest {
        cabinet: base_cabinet(),
        dossier: base_dossier(),
        known_dossiers: vec![],
        voucher_kind: VoucherKind::FF,
        extraction: purchase_extraction_19(),
        source_reference: "scan-001.pdf".into(),
        manual_stamp_override: None,
        manual_stamp_reason: None,
        payment_mode: None,
        entry_type_override: None,
        auxiliary_account: None,
        schedule_lines: vec![],
        approvals: vec![],
        attempt_id: Some("test-attempt-001".into()),
        evaluation_date: None,
    }
}

#[test]
fn unverified_138_profile_yields_sandbox_only_and_exact_138_char_layout() {
    let req = base_request();
    assert!(!req.dossier.serialization_profile.verified_138_profile);

    let res = export_pnm(&req);
    assert_eq!(res.status, ExportStatus::SandboxOnly);
    assert_ne!(res.status, ExportStatus::ReadyToImport);

    // Gate ordering check
    let gate_order: Vec<GateName> = res.treatment_log.gate_results.iter().map(|g| g.gate).collect();
    assert_eq!(
        gate_order,
        vec![
            GateName::SchemaAndVerification,
            GateName::IdentityAndMatricule,
            GateName::AccountingBalanceAndControl,
            GateName::AccountantApproval,
            GateName::FixedWidthAndEncoding,
        ]
    );

    let pnm = res.pnm_text.expect("sandbox PNM text should be emitted");
    let lines: Vec<&str> = pnm.split("\r\n").filter(|l| !l.is_empty()).collect();
    assert_eq!(lines[0], "ALPHA DISTRIB SARL"); // independent from display_name
    assert_eq!(lines.len(), 5); // header + net + VAT + stamp + 401

    for mov in &lines[1..] {
        assert_eq!(mov.chars().count(), 138, "line must be 138 chars: '{mov}'");
        assert_eq!(&mov[0..3], "ACH"); // cabinet purchase default journal
        assert_eq!(&mov[3..9], "150326"); // JJMMAA
        assert_eq!(&mov[9..11], "FF");
        assert_eq!(&mov[104..105], "N"); // default entry type N
        assert_eq!(&mov[105..138], &" ".repeat(33)); // unused piece no + reserved spaces
    }

    // Verify exact SHA-256 correlation
    assert_eq!(res.pnm_sha256.as_deref(), Some(sha256_hex(pnm.as_bytes()).as_str()));
    assert_eq!(res.treatment_log.pnm_sha256, res.pnm_sha256);
    assert_eq!(res.treatment_log.timbre_source, TimbreSource::OcrTimbre);
    assert_eq!(res.treatment_log.timbre_amount.as_deref(), Some("1.000"));
    assert_eq!(res.treatment_log.supplier_match_state, SupplierMatchState::NoMatch);
    assert_eq!(
        res.treatment_log.dossier_selection_state,
        DossierSelectionState::Selected {
            dossier_id: "dos_alpha".into()
        }
    );
}

#[test]
fn verified_138_profile_allows_ready_to_import_when_all_gates_pass() {
    let mut req = base_request();
    req.dossier.serialization_profile.verified_138_profile = true;
    req.dossier.serialization_profile.verification_reference = Some("fixture-tn-138-sanitized".into());

    let res = export_pnm(&req);
    assert_eq!(res.status, ExportStatus::ReadyToImport);
    assert!(res.treatment_log.verified_138_profile);
}

#[test]
fn header_rejects_crlf_and_30_char_overflow() {
    let mut req = base_request();
    req.dossier.sage_header_name = "BAD\r\nHEADER".into();
    let res = export_pnm(&req);
    assert_eq!(res.status, ExportStatus::Blocked);
    assert_eq!(res.treatment_log.gate_results[0].outcome, GateOutcome::Failed);
    assert!(res.pnm_text.is_none());

    let mut req2 = base_request();
    req2.dossier.sage_header_name = "1234567890123456789012345678901".into(); // 31 chars
    let res2 = export_pnm(&req2);
    assert_eq!(res2.status, ExportStatus::Blocked);
    assert_eq!(res2.treatment_log.gate_results[0].outcome, GateOutcome::Failed);
}

#[test]
fn entry_type_a_or_s_requires_explicit_verification() {
    let mut req = base_request();
    req.entry_type_override = Some(EntryType::A);
    let res = export_pnm(&req);
    assert_eq!(res.status, ExportStatus::Blocked);
    assert!(
        res.treatment_log.gate_results[0]
            .messages
            .iter()
            .any(|m| m.contains("entry_type"))
    );

    req.dossier.serialization_profile.verified_entry_types.push(EntryType::A);
    let res2 = export_pnm(&req);
    assert_eq!(res2.status, ExportStatus::SandboxOnly);
}

#[test]
fn duplicate_matricule_is_blocked_unless_named_reasoned_override() {
    let mut req = base_request();
    let mut other = base_dossier();
    other.dossier_id = "dos_branch".into();
    other.sage_header_name = "ALPHA BRANCH".into();
    other.fiscal_matricule = "1234567am000".into(); // same normalized matricule!
    req.known_dossiers.push(other);

    let res = export_pnm(&req);
    assert_eq!(res.status, ExportStatus::Blocked);
    assert!(matches!(
        res.treatment_log.dossier_selection_state,
        DossierSelectionState::DuplicateBlocked { .. }
    ));

    req.approvals.push(ApprovalRecord {
        scope: "duplicate_matricule".into(),
        approved_by: "expert_comptable".into(),
        reason: "Succursale légale avec même MF".into(),
    });
    let res2 = export_pnm(&req);
    assert_eq!(res2.status, ExportStatus::SandboxOnly);
    assert!(matches!(
        res2.treatment_log.dossier_selection_state,
        DossierSelectionState::DuplicateOverridden { .. }
    ));
}

#[test]
fn near_matricule_match_is_surfaced_and_never_silently_resolved() {
    let mut req = base_request();
    req.extraction.supplier_matricule_fiscal = Some("1234567/A/M/001".into()); // edit distance 1 from dossier!
    let res = export_pnm(&req);
    assert_eq!(res.status, ExportStatus::Blocked);
    assert!(matches!(
        res.treatment_log.supplier_match_state,
        SupplierMatchState::AmbiguousNearMatch { .. }
    ));
}

#[test]
fn conditional_vat_accounts_and_sale_defaults_work_for_13_and_7_percent() {
    let mut req = base_request();
    req.voucher_kind = VoucherKind::FC;
    // Clear unused purchase VAT accounts to confirm conditional requirement.
    req.dossier.vat_accounts.deductible_19 = None;
    req.dossier.vat_accounts.deductible_13 = None;
    req.dossier.vat_accounts.deductible_7 = None;
    req.dossier.vat_accounts.collected_19 = None;
    req.extraction.net_total = Some("200.000".into());
    req.extraction.vat_total = Some("20.000".into());
    req.extraction.stamp_duty = Some("1.000".into());
    req.extraction.gross_total = Some("221.000".into());
    req.extraction.vat_breakdown = vec![
        VatLine {
            rate: Some("13%".into()),
            base: Some("100.000".into()),
            amount: Some("13.000".into()),
        },
        VatLine {
            rate: Some("7%".into()),
            base: Some("100.000".into()),
            amount: Some("7.000".into()),
        },
    ];

    let res = export_pnm(&req);
    assert_eq!(res.status, ExportStatus::SandboxOnly);
    assert_eq!(res.treatment_log.selected_accounts.get("vat_13%").map(String::as_str), Some("4367113"));
    assert_eq!(res.treatment_log.selected_accounts.get("vat_7%").map(String::as_str), Some("4367107"));
    assert_eq!(res.treatment_log.selected_accounts.get("collective_411").map(String::as_str), Some("411000"));
    assert!(res.lines.iter().all(|l| l.journal_code == "VT" && l.piece_type == VoucherKind::FC));
}

#[test]
fn fallback_account_requires_explicit_approval() {
    let mut req = base_request();
    req.dossier.expense_accounts.clear();
    req.dossier
        .fallback_accounts
        .insert(CompanyDossier::mapping_key(Direction::Purchase, VoucherKind::FF), "609999".into());

    let res = export_pnm(&req);
    assert_eq!(res.status, ExportStatus::Blocked);
    assert_eq!(res.treatment_log.gate_results[3].outcome, GateOutcome::Failed);

    req.approvals.push(ApprovalRecord {
        scope: "fallback_account".into(),
        approved_by: "senior_accountant".into(),
        reason: "Unmapped supplier category reviewed".into(),
    });
    let res2 = export_pnm(&req);
    assert_eq!(res2.status, ExportStatus::SandboxOnly);
}

#[test]
fn ocr_timbre_mismatch_blocks_without_approval_and_override_takes_precedence() {
    let mut req = base_request();
    req.extraction.stamp_duty = Some("2.000".into()); // mismatches approved rule 1.000
    req.extraction.gross_total = Some("121.000".into());

    let res = export_pnm(&req);
    assert_eq!(res.status, ExportStatus::Blocked);
    assert_eq!(res.treatment_log.timbre_source, TimbreSource::OcrTimbre);
    assert_eq!(res.treatment_log.gate_results[3].outcome, GateOutcome::Failed);

    req.approvals.push(ApprovalRecord {
        scope: "ocr_timbre_mismatch".into(),
        approved_by: "accountant_a".into(),
        reason: "Confirmed paper stamp value".into(),
    });
    let res2 = export_pnm(&req);
    assert_eq!(res2.status, ExportStatus::SandboxOnly);

    // Manual override takes highest precedence over OCR timbre and rule.
    req.manual_stamp_override = Some("1.000".into());
    req.manual_stamp_reason = Some("Confirmed fiscal stamp override".into());
    req.extraction.gross_total = Some("120.000".into());
    let res3 = export_pnm(&req);
    assert_eq!(res3.status, ExportStatus::SandboxOnly);
    assert_eq!(res3.treatment_log.timbre_source, TimbreSource::ManualOverride);
}

#[test]
fn expired_or_ambiguous_stamp_rule_makes_calculation_pending() {
    let mut req = base_request();
    req.extraction.stamp_duty = None;
    req.extraction.gross_total = Some("119.000".into());
    req.evaluation_date = Some("2028-01-01".into()); // outside 2025..2026 rule range

    let res = export_pnm(&req);
    assert_eq!(res.status, ExportStatus::SandboxOnly);
    assert_eq!(res.treatment_log.timbre_source, TimbreSource::PendingRule);
    assert!(res.treatment_log.warnings.iter().any(|w| w.contains("pending")));
}

#[test]
fn zero_lines_are_dropped_and_unbalanced_voucher_is_blocked() {
    let mut req = base_request();
    req.cabinet.reference_rules.clear(); // no stamp rule so 0.000 is not an OCR mismatch
    req.extraction.stamp_duty = Some("0.000".into());
    req.extraction.gross_total = Some("119.000".into());
    req.dossier.stamp_duty_account = None; // not required when stamp is zero!

    let res = export_pnm(&req);
    assert_eq!(res.status, ExportStatus::SandboxOnly);
    assert_eq!(res.lines.len(), 3); // net + VAT + 401 (zero stamp dropped)

    req.extraction.gross_total = Some("119.001".into()); // unbalanced by 1 millime!
    let res2 = export_pnm(&req);
    assert_eq!(res2.status, ExportStatus::Blocked);
    assert_eq!(res2.treatment_log.gate_results[2].outcome, GateOutcome::Failed);
}

#[test]
fn xe_schedule_is_gated_and_validates_sum_equality_when_verified() {
    let mut req = base_request();
    req.dossier.auxiliary_policy.enabled = true;
    req.dossier.auxiliary_policy.xe_enabled = true;
    req.dossier.auxiliary_policy.verified_xe_import = false;
    req.auxiliary_account = Some("FOURN01".into());
    req.schedule_lines = vec![
        AuxiliaryScheduleLine {
            due_date: Some("2026-04-15".into()),
            amount: "60.000".into(),
            label: None,
        },
        AuxiliaryScheduleLine {
            due_date: Some("2026-05-15".into()),
            amount: "60.000".into(),
            label: None,
        },
    ];

    let blocked = export_pnm(&req);
    assert_eq!(blocked.status, ExportStatus::Blocked);
    assert_eq!(blocked.treatment_log.gate_results[0].outcome, GateOutcome::Failed);

    req.dossier.auxiliary_policy.verified_xe_import = true;
    let ok = export_pnm(&req);
    assert_eq!(ok.status, ExportStatus::SandboxOnly);
    assert_eq!(ok.lines.iter().filter(|l| l.account_type == 'X').count(), 1);
    assert_eq!(ok.lines.iter().filter(|l| l.account_type == 'E').count(), 2);

    req.schedule_lines[1].amount = "59.000".into();
    let bad_sum = export_pnm(&req);
    assert_eq!(bad_sum.status, ExportStatus::Blocked);
    assert_eq!(bad_sum.treatment_log.gate_results[2].outcome, GateOutcome::Failed);
}

#[test]
fn atomic_artifact_writes_correlate_attempt_and_redact_pii() {
    let dir = tempfile::tempdir().unwrap();
    let req = base_request();
    let res = export_pnm(&req);
    let written = write_export_artifacts(&res, dir.path()).unwrap();

    let pnm_path = written.pnm_path.expect("pnm file written");
    let pnm_bytes = std::fs::read(&pnm_path).unwrap();
    assert_eq!(sha256_hex(&pnm_bytes), res.pnm_sha256.unwrap());

    let log_text = std::fs::read_to_string(&written.treatment_log_path).unwrap();
    assert!(log_text.contains("test-attempt-001"));
    assert!(res.treatment_log.timestamp_utc.ends_with('Z'));
    assert_eq!(res.treatment_log.timestamp_utc.len(), 20);
    assert!(!log_text.contains("9876543/B/M/000"), "full supplier matricule must be redacted");
    assert!(!log_text.contains("Fournisseur Sanitized SARL"), "full supplier name must be redacted");
}

#[test]
fn non_ascii_windows_1252_writes_exact_138_encoded_bytes_and_matching_sha256() {
    let dir = tempfile::tempdir().unwrap();
    let mut req = base_request();
    req.attempt_id = Some("cp1252-attempt".into());
    req.dossier.sage_header_name = "SOCIÉTÉ ALPHA".into();
    req.extraction.supplier_name = Some("Café €uro".into());

    let res = export_pnm(&req);
    assert_eq!(res.status, ExportStatus::SandboxOnly);
    let written = write_export_artifacts(&res, dir.path()).unwrap();
    let disk_bytes = std::fs::read(written.pnm_path.unwrap()).unwrap();

    // Exact SHA-256 match between treatment log and actual bytes on disk.
    assert_eq!(sha256_hex(&disk_bytes), res.pnm_sha256.unwrap());
    // Windows-1252 single-byte encoding for 'É' (0xC9) and 'é' (0xE9), not 2-byte UTF-8.
    assert!(disk_bytes.contains(&0xC9));
    assert!(disk_bytes.contains(&0xE9));
    for line in disk_bytes.split(|&b| b == b'\n').skip(1).filter(|l| !l.is_empty()) {
        let stripped = line.strip_suffix(b"\r").unwrap_or(line);
        assert_eq!(stripped.len(), 138, "encoded line must be exactly 138 bytes");
    }
}

#[test]
fn exact_decimal_and_code_page_helpers_match_spec() {
    // 0.1 + 0.2 == 0.3 exactly
    let a = Decimal::parse("0.1").unwrap();
    let b = Decimal::parse("0.2").unwrap();
    let sum = a.checked_add(b).unwrap();
    assert!(sum.eq_value(Decimal::parse("0.3").unwrap()));

    let formatted = Decimal::parse("12.3455")
        .unwrap()
        .format_fixed_width(20, 3, ',', RoundingMode::HalfUp, SignFormat::LeadingMinus, PaddingFormat::LeftSpace)
        .unwrap();
    assert_eq!(formatted.len(), 20);
    assert!(formatted.ends_with("12,346"));

    // Empty SHA-256 known FIPS 180-4 test vector
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );

    // Code page rejects unrepresentable character
    assert!(CodePage::Iso88591.encode("€").is_err());
    assert_eq!(CodePage::Windows1252.encode("€").unwrap(), vec![0x80]);

    // LF line ending supported
    let mut req = base_request();
    req.dossier.serialization_profile.line_ending = LineEnding::Lf;
    let res = export_pnm(&req);
    assert!(!res.pnm_text.unwrap().contains("\r\n"));
}
