use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub use crate::config::ExportStatus;

use crate::config::{
    CURRENT_SCHEMA_VERSION, CabinetSpec, CompanyDossier, Direction, EntryType, RuleStatus,
    TunisiaRule, VoucherKind, find_duplicate_headers, is_safe_id, levenshtein,
    normalize_matricule, validate_sage_header, write_atomic_bytes,
};
use crate::model::InvoiceExtraction;
use crate::money::Decimal;
use crate::sha256::sha256_hex;

pub const PNM_LINE_WIDTH: usize = 138;
static ATTEMPT_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateName {
    SchemaAndVerification,
    IdentityAndMatricule,
    AccountingBalanceAndControl,
    AccountantApproval,
    FixedWidthAndEncoding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateOutcome {
    Passed,
    Warning,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateResult {
    pub gate: GateName,
    pub outcome: GateOutcome,
    pub messages: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupplierMatchState {
    ExactMatch,
    AmbiguousNearMatch { candidates: Vec<String> },
    NoMatch,
    MissingMatricule,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DossierSelectionState {
    Selected { dossier_id: String },
    DuplicateBlocked { conflicting_dossier_ids: Vec<String> },
    DuplicateOverridden { conflicting_dossier_ids: Vec<String>, approved_by: String, reason: String },
    HeaderConflict { conflicting_dossier_ids: Vec<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimbreSource {
    None,
    DossierOverride,
    ManualOverride,
    OcrTimbre,
    ReferenceRule,
    PendingRule,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRecord {
    /// E.g. `"fallback_account"`, `"ocr_timbre_mismatch"`, `"duplicate_matricule"`, `"warning:..."`.
    pub scope: String,
    pub approved_by: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuxiliaryScheduleLine {
    pub due_date: Option<String>,
    pub amount: String,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportRequest {
    pub cabinet: CabinetSpec,
    pub dossier: CompanyDossier,
    /// Other known dossiers for uniqueness and duplicate-matricule checks.
    #[serde(default)]
    pub known_dossiers: Vec<CompanyDossier>,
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
    /// Optional E (due-date schedule) lines paired with an X auxiliary line.
    #[serde(default)]
    pub schedule_lines: Vec<AuxiliaryScheduleLine>,
    #[serde(default)]
    pub approvals: Vec<ApprovalRecord>,
    /// Optional attempt id override for deterministic tests; otherwise generated.
    #[serde(default)]
    pub attempt_id: Option<String>,
    /// Optional evaluation date (`YYYY-MM-DD`) overriding dossier pinned effective date / document date.
    #[serde(default)]
    pub evaluation_date: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovementLine {
    pub journal_code: String,
    pub piece_date: String,
    pub piece_type: VoucherKind,
    pub general_account: String,
    pub account_type: char,
    pub auxiliary_account: String,
    pub reference: String,
    pub label: String,
    pub payment_mode: char,
    pub due_date: String,
    pub side: char, // 'D' or 'C'
    pub amount: String,
    pub entry_type: EntryType,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TreatmentLog {
    pub schema_version: u32,
    pub attempt_id: String,
    pub timestamp_utc: String,
    pub cabinet_id: String,
    pub dossier_id: String,
    pub rule_set_version: Option<String>,
    pub source_reference: String,
    pub supplier_match_state: SupplierMatchState,
    pub dossier_selection_state: DossierSelectionState,
    pub supplier_matricule_redacted: Option<String>,
    pub supplier_name_redacted: Option<String>,
    pub selected_rule_ids: Vec<String>,
    pub selected_accounts: BTreeMap<String, String>,
    pub timbre_source: TimbreSource,
    pub timbre_amount: Option<String>,
    pub gate_results: Vec<GateResult>,
    pub warnings: Vec<String>,
    pub approvals: Vec<ApprovalRecord>,
    pub pnm_sha256: Option<String>,
    pub verified_138_profile: bool,
    pub status: ExportStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportResult {
    pub status: ExportStatus,
    pub attempt_id: String,
    pub pnm_text: Option<String>,
    /// Exact encoded bytes written to disk and hashed into `pnm_sha256`.
    #[serde(skip)]
    pub pnm_bytes: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pnm_bytes_len: Option<usize>,
    pub pnm_sha256: Option<String>,
    pub lines: Vec<MovementLine>,
    pub treatment_log: TreatmentLog,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WrittenArtifacts {
    pub attempt_id: String,
    pub pnm_path: Option<PathBuf>,
    pub treatment_log_path: PathBuf,
}

/// Primary orchestration seam for Sage 100 Tunisia 138-character PNM export.
///
/// Gates always execute in order:
/// 1. Schema, configuration, and verification
/// 2. Duplicate / matricule / overrides
/// 3. Accounting balance, controls, X/E consistency, and zero-line handling
/// 4. Accountant approval
/// 5. Fixed-width 138-character and encoding checks
pub fn export_pnm(req: &ExportRequest) -> ExportResult {
    let attempt_id = req.attempt_id.clone().unwrap_or_else(next_attempt_id);
    let timestamp_utc = now_utc_iso();
    let profile = &req.dossier.serialization_profile;
    let direction = req.voucher_kind.direction();
    let effective_entry_type = req.entry_type_override.unwrap_or(profile.entry_type);

    let mut gate_results: Vec<GateResult> = Vec::with_capacity(5);
    let mut warnings: Vec<String> = Vec::new();
    let mut pending_approvals_needed: Vec<String> = Vec::new();
    let mut selected_accounts: BTreeMap<String, String> = BTreeMap::new();
    let mut selected_rule_ids: Vec<String> = Vec::new();
    let mut movement_lines: Vec<MovementLine> = Vec::new();

    // -------------------------------------------------------------------------
    // Gate 1: Schema, configuration, and verification
    // -------------------------------------------------------------------------
    let mut g1_errors = Vec::new();
    let mut g1_warnings = Vec::new();

    if req.cabinet.schema_version != CURRENT_SCHEMA_VERSION {
        g1_errors.push(format!(
            "unsupported cabinet schema_version {} (expected {CURRENT_SCHEMA_VERSION})",
            req.cabinet.schema_version
        ));
    }
    if req.dossier.schema_version != CURRENT_SCHEMA_VERSION {
        g1_errors.push(format!(
            "unsupported dossier schema_version {} (expected {CURRENT_SCHEMA_VERSION})",
            req.dossier.schema_version
        ));
    }
    if req.cabinet.cabinet_id.trim().is_empty() {
        g1_errors.push("cabinet_id must not be empty".into());
    }
    if req.dossier.dossier_id.trim().is_empty() {
        g1_errors.push("dossier_id must not be empty".into());
    }
    if let Err(err) = validate_sage_header(&req.dossier.sage_header_name, profile.code_page) {
        g1_errors.push(err);
    }
    if !matches!(profile.decimal_separator, '.' | ',') {
        g1_errors.push(format!(
            "unsupported decimal_separator '{}'",
            profile.decimal_separator
        ));
    }
    if profile.fraction_digits > 6 {
        g1_errors.push(format!(
            "fraction_digits {} exceeds supported limit 6",
            profile.fraction_digits
        ));
    }
    if effective_entry_type != EntryType::N
        && !profile.verified_entry_types.contains(&effective_entry_type)
    {
        g1_errors.push(format!(
            "entry_type '{}' requires explicit verification before export",
            effective_entry_type.as_char()
        ));
    }
    if req.dossier.auxiliary_policy.xe_enabled && !req.dossier.auxiliary_policy.verified_xe_import {
        g1_errors.push(
            "auxiliary X/E behavior is gated until verified 138 import specification/fixture is confirmed".into(),
        );
    }
    if !profile.verified_138_profile {
        g1_warnings.push(
            "serialization profile verified_138_profile=false; output restricted to sandbox_only".into(),
        );
    }

    gate_results.push(finish_gate(
        GateName::SchemaAndVerification,
        g1_errors,
        g1_warnings,
        &mut warnings,
    ));

    // -------------------------------------------------------------------------
    // Gate 2: Duplicate / matricule / overrides
    // -------------------------------------------------------------------------
    let mut g2_errors = Vec::new();
    let mut g2_warnings = Vec::new();

    let dossier_norm = normalize_matricule(&req.dossier.fiscal_matricule);
    let duplicate_ids: Vec<String> = if dossier_norm.is_empty() {
        g2_errors.push("dossier fiscal_matricule is empty after normalization".into());
        Vec::new()
    } else {
        req.known_dossiers
            .iter()
            .filter(|d| d.dossier_id != req.dossier.dossier_id)
            .filter(|d| normalize_matricule(&d.fiscal_matricule) == dossier_norm)
            .map(|d| d.dossier_id.clone())
            .collect()
    };

    let duplicate_headers: Vec<String> = find_duplicate_headers(&req.known_dossiers, &req.dossier)
        .into_iter()
        .map(String::from)
        .collect();

    let duplicate_override = find_valid_approval(&req.approvals, "duplicate_matricule");

    let dossier_selection_state = if !duplicate_headers.is_empty() {
        g2_errors.push(format!(
            "duplicate sage_header_name conflicts with dossiers: {}",
            duplicate_headers.join(", ")
        ));
        DossierSelectionState::HeaderConflict {
            conflicting_dossier_ids: duplicate_headers,
        }
    } else if !duplicate_ids.is_empty() {
        if let Some(ov) = duplicate_override {
            g2_warnings.push(format!(
                "duplicate normalized matricule overridden by {} ({})",
                ov.approved_by, ov.reason
            ));
            DossierSelectionState::DuplicateOverridden {
                conflicting_dossier_ids: duplicate_ids,
                approved_by: ov.approved_by.clone(),
                reason: ov.reason.clone(),
            }
        } else {
            g2_errors.push(format!(
                "duplicate normalized fiscal_matricule conflicts with dossiers: {}",
                duplicate_ids.join(", ")
            ));
            DossierSelectionState::DuplicateBlocked {
                conflicting_dossier_ids: duplicate_ids,
            }
        }
    } else {
        DossierSelectionState::Selected {
            dossier_id: req.dossier.dossier_id.clone(),
        }
    };

    let supplier_raw = req
        .extraction
        .supplier_matricule_fiscal
        .as_deref()
        .unwrap_or("")
        .trim();
    let supplier_norm = normalize_matricule(supplier_raw);
    let supplier_match_state = if supplier_norm.is_empty() {
        g2_warnings.push("supplier fiscal matricule missing on extracted voucher".into());
        SupplierMatchState::MissingMatricule
    } else if supplier_norm == dossier_norm {
        SupplierMatchState::ExactMatch
    } else {
        // Check exact matches against other known dossiers first, then near matches.
        let mut exact_others: Vec<String> = req
            .known_dossiers
            .iter()
            .filter(|d| normalize_matricule(&d.fiscal_matricule) == supplier_norm)
            .map(|d| d.dossier_id.clone())
            .collect();
        if exact_others.len() > 1 {
            exact_others.sort();
            g2_errors.push(format!(
                "ambiguous supplier matricule matches multiple dossiers: {}",
                exact_others.join(", ")
            ));
            SupplierMatchState::AmbiguousNearMatch {
                candidates: exact_others,
            }
        } else if exact_others.len() == 1 {
            // Valid distinct counterparty matching a known dossier (still surfaced cleanly).
            SupplierMatchState::ExactMatch
        } else {
            let mut near: Vec<String> = req
                .known_dossiers
                .iter()
                .filter(|d| d.dossier_id != req.dossier.dossier_id)
                .filter(|d| {
                    let dn = normalize_matricule(&d.fiscal_matricule);
                    !dn.is_empty() && levenshtein(&supplier_norm, &dn) <= 2
                })
                .map(|d| d.dossier_id.clone())
                .collect();
            if !dossier_norm.is_empty() && levenshtein(&supplier_norm, &dossier_norm) <= 2 {
                near.push(req.dossier.dossier_id.clone());
            }
            if !near.is_empty() {
                near.sort();
                near.dedup();
                g2_errors.push(format!(
                    "ambiguous near matricule match detected; explicit selection required: {}",
                    near.join(", ")
                ));
                SupplierMatchState::AmbiguousNearMatch { candidates: near }
            } else {
                SupplierMatchState::NoMatch
            }
        }
    };

    gate_results.push(finish_gate(
        GateName::IdentityAndMatricule,
        g2_errors,
        g2_warnings,
        &mut warnings,
    ));

    // -------------------------------------------------------------------------
    // Gate 3: Accounting balance, controls, X/E consistency, zero-line handling
    // -------------------------------------------------------------------------
    let mut g3_errors = Vec::new();
    let mut g3_warnings = Vec::new();
    let mut timbre_source = TimbreSource::None;
    let mut timbre_amount: Option<Decimal> = None;

    let journal_code = resolve_journal_code(req);
    let piece_type = resolve_piece_type(req);
    let piece_date = match req
        .extraction
        .document_date
        .as_deref()
        .and_then(format_jjmmaa)
    {
        Some(d) => d,
        None => {
            g3_errors.push("missing or invalid document_date (expected YYYY-MM-DD or DD/MM/YYYY)".into());
            "      ".into()
        }
    };
    let due_date = req
        .extraction
        .due_date
        .as_deref()
        .and_then(format_jjmmaa)
        .unwrap_or_else(|| "      ".into());
    let reference = req
        .extraction
        .document_number
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_string();
    if reference.is_empty() {
        g3_errors.push("missing document_number".into());
    }

    let label = build_label(req);
    let payment_mode = req.payment_mode.unwrap_or('S');

    let net_total = parse_required_decimal(req.extraction.net_total.as_deref(), "net_total", &mut g3_errors);
    let gross_total =
        parse_required_decimal(req.extraction.gross_total.as_deref(), "gross_total", &mut g3_errors);
    let ocr_stamp = match req.extraction.stamp_duty.as_deref() {
        Some(s) if !s.trim().is_empty() => match Decimal::parse(s) {
            Ok(v) => Some(v),
            Err(e) => {
                g3_errors.push(format!("invalid stamp_duty: {e}"));
                None
            }
        },
        _ => None,
    };

    // Resolve stamp precedence: dossier/manual override -> OCR timbre -> approved reference rule.
    let eval_date = req
        .evaluation_date
        .as_deref()
        .or(req.dossier.pinned_effective_date.as_deref())
        .or(req.extraction.document_date.as_deref());

    let stamp_eligible = req.dossier.stamp_policy.eligible_voucher_kinds.is_empty()
        || req
            .dossier
            .stamp_policy
            .eligible_voucher_kinds
            .contains(&req.voucher_kind);

    let rule_resolution = resolve_stamp_rule(
        &req.cabinet,
        req.dossier.pinned_rule_set_version.as_deref(),
        eval_date,
        req.voucher_kind,
    );

    if let Some(ref manual) = req.manual_stamp_override {
        match Decimal::parse(manual) {
            Ok(val) => {
                timbre_source = TimbreSource::ManualOverride;
                timbre_amount = Some(val);
            }
            Err(e) => g3_errors.push(format!("invalid manual_stamp_override: {e}")),
        }
    } else if let Some(ref ov) = req.dossier.stamp_policy.override_amount {
        match Decimal::parse(ov) {
            Ok(val) => {
                timbre_source = TimbreSource::DossierOverride;
                timbre_amount = Some(val);
            }
            Err(e) => g3_errors.push(format!("invalid dossier stamp_policy.override_amount: {e}")),
        }
    } else if let Some(ocr_val) = ocr_stamp {
        timbre_source = TimbreSource::OcrTimbre;
        timbre_amount = Some(ocr_val);
        if let RuleLookup::Resolved(rule, rule_val) = &rule_resolution {
            selected_rule_ids.push(rule.rule_id.clone());
            if !ocr_val.eq_value(*rule_val) {
                g3_warnings.push(format!(
                    "OCR timbre ({}) mismatches reference rule '{}' ({})",
                    ocr_val.to_canonical_string(profile.fraction_digits, req.dossier.rounding_mode),
                    rule.rule_id,
                    rule_val.to_canonical_string(profile.fraction_digits, req.dossier.rounding_mode),
                ));
                pending_approvals_needed.push("ocr_timbre_mismatch".into());
            }
        }
    } else if stamp_eligible {
        match &rule_resolution {
            RuleLookup::Resolved(rule, val) => {
                selected_rule_ids.push(rule.rule_id.clone());
                timbre_source = TimbreSource::ReferenceRule;
                timbre_amount = Some(*val);
            }
            RuleLookup::Pending(reason) => {
                timbre_source = TimbreSource::PendingRule;
                g3_warnings.push(format!("stamp rule automatic calculation pending: {reason}"));
            }
            RuleLookup::NotApplicable => {
                timbre_source = TimbreSource::None;
                timbre_amount = Some(Decimal::ZERO);
            }
        }
    } else {
        timbre_source = TimbreSource::None;
        timbre_amount = Some(Decimal::ZERO);
    }

    // If dossier/manual override disagrees with OCR timbre, flag for review and require approval.
    if matches!(
        timbre_source,
        TimbreSource::DossierOverride | TimbreSource::ManualOverride
    ) && let (Some(chosen), Some(ocr_val)) = (timbre_amount, ocr_stamp)
        && !chosen.eq_value(ocr_val)
    {
        g3_warnings.push(format!(
            "selected stamp override ({}) differs from OCR timbre ({})",
            chosen.to_canonical_string(profile.fraction_digits, req.dossier.rounding_mode),
            ocr_val.to_canonical_string(profile.fraction_digits, req.dossier.rounding_mode),
        ));
        let has_reason = match timbre_source {
            TimbreSource::ManualOverride => req
                .manual_stamp_reason
                .as_deref()
                .is_some_and(|r| !r.trim().is_empty()),
            TimbreSource::DossierOverride => req
                .dossier
                .stamp_policy
                .override_reason
                .as_deref()
                .is_some_and(|r| !r.trim().is_empty()),
            _ => false,
        };
        if !has_reason {
            pending_approvals_needed.push("ocr_timbre_mismatch".into());
        }
    }

    // Resolve accounts (expense/fallback, VAT 19/13/7, 401/411 collective, stamp duty).
    let mapping_key = CompanyDossier::mapping_key(direction, req.voucher_kind);
    let expense_account = if let Some(acc) = req.dossier.expense_accounts.get(&mapping_key) {
        selected_accounts.insert("expense".into(), acc.clone());
        Some(acc.clone())
    } else if let Some(fb) = req.dossier.fallback_accounts.get(&mapping_key) {
        selected_accounts.insert("expense_fallback".into(), fb.clone());
        g3_warnings.push(format!(
            "using fallback account '{fb}' for unmapped key '{mapping_key}'; explicit approval required"
        ));
        pending_approvals_needed.push("fallback_account".into());
        Some(fb.clone())
    } else {
        g3_errors.push(format!(
            "missing expense/fallback account mapping for '{mapping_key}'"
        ));
        None
    };

    let collective_account = match direction {
        Direction::Purchase => req.dossier.collective_accounts.supplier_401.clone(),
        Direction::Sale => req.dossier.collective_accounts.customer_411.clone(),
    };
    let collective_account = match collective_account {
        Some(acc) if !acc.trim().is_empty() => {
            selected_accounts.insert(
                if direction == Direction::Purchase {
                    "collective_401".into()
                } else {
                    "collective_411".into()
                },
                acc.clone(),
            );
            Some(acc)
        }
        _ => {
            let label = if direction == Direction::Purchase {
                "supplier_401"
            } else {
                "customer_411"
            };
            g3_errors.push(format!("missing collective account {label}"));
            None
        }
    };

    // Determine sides based on voucher kind (normal vs credit note).
    let (base_side, collective_side) = match req.voucher_kind {
        VoucherKind::FF => ('D', 'C'),
        VoucherKind::AF => ('C', 'D'),
        VoucherKind::FC => ('C', 'D'),
        VoucherKind::AC => ('D', 'C'),
    };

    let rounding = req.dossier.rounding_mode;
    let scale = profile.fraction_digits;
    let push_if_nonzero = |lines: &mut Vec<MovementLine>,
                           general_account: &str,
                           account_type: char,
                           auxiliary_account: &str,
                           due: &str,
                           side: char,
                           amount: Decimal| {
        let rounded = amount.rescale(scale, rounding);
        if rounded.is_zero() {
            return;
        }
        lines.push(MovementLine {
            journal_code: journal_code.clone(),
            piece_date: piece_date.clone(),
            piece_type,
            general_account: general_account.to_string(),
            account_type,
            auxiliary_account: auxiliary_account.to_string(),
            reference: reference.clone(),
            label: label.clone(),
            payment_mode,
            due_date: due.to_string(),
            side,
            amount: rounded.abs().to_canonical_string(scale, rounding),
            entry_type: effective_entry_type,
        });
    };

    // The extracted data keeps the printed HT; only the accounting line is adjusted.
    let line_net = net_total.map(|net| {
        let stamp = timbre_amount.unwrap_or(Decimal::ZERO);
        let ht = net_without_stamp(net, stamp, &req.extraction.vat_breakdown);
        if !ht.eq_value(net) {
            g3_warnings.push(format!(
                "printed HT {} includes the stamp duty: booked {} on the HT account",
                net.to_canonical_string(scale, rounding),
                ht.to_canonical_string(scale, rounding),
            ));
        }
        ht
    });

    if let (Some(net), Some(exp_acc)) = (line_net, &expense_account) {
        push_if_nonzero(
            &mut movement_lines,
            exp_acc,
            'G',
            "",
            "      ",
            base_side,
            net,
        );
    }

    // VAT lines (conditional account requirement only when a non-zero VAT line is emitted).
    for vat in &req.extraction.vat_breakdown {
        let rate = match vat.rate.as_deref() {
            Some(r) if !r.trim().is_empty() => r.trim(),
            _ => continue,
        };
        let amount = match vat.amount.as_deref() {
            Some(a) if !a.trim().is_empty() => match Decimal::parse(a) {
                Ok(v) => v,
                Err(e) => {
                    g3_errors.push(format!("invalid VAT amount for rate {rate}: {e}"));
                    continue;
                }
            },
            _ => continue,
        };
        if amount.rescale(scale, rounding).is_zero() {
            continue;
        }
        match req.dossier.vat_accounts.select(direction, rate) {
            Some(vat_acc) => {
                selected_accounts.insert(format!("vat_{rate}"), vat_acc.to_string());
                push_if_nonzero(
                    &mut movement_lines,
                    vat_acc,
                    'G',
                    "",
                    "      ",
                    base_side,
                    amount,
                );
            }
            None => g3_errors.push(format!(
                "missing VAT account for {direction:?} rate '{rate}'"
            )),
        }
    }

    // Stamp-duty leg (conditional account requirement only when non-zero).
    if let Some(stamp) = timbre_amount {
        let rounded_stamp = stamp.rescale(scale, rounding);
        if !rounded_stamp.is_zero() {
            match &req.dossier.stamp_duty_account {
                Some(acc) if !acc.trim().is_empty() => {
                    selected_accounts.insert("stamp_duty".into(), acc.clone());
                    push_if_nonzero(
                        &mut movement_lines,
                        acc,
                        'G',
                        "",
                        "      ",
                        base_side,
                        rounded_stamp,
                    );
                }
                _ => g3_errors.push("missing stamp_duty_account for non-zero timbre line".into()),
            }
        }
    }

    // Collective leg (401/411) + optional X/E schedule check.
    if let (Some(gross), Some(col_acc)) = (gross_total, &collective_account) {
        let use_xe = req.dossier.auxiliary_policy.xe_enabled
            && req.dossier.auxiliary_policy.verified_xe_import
            && !req.schedule_lines.is_empty();
        let aux_acc = req
            .auxiliary_account
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| {
                let supplier_key = normalize_matricule(supplier_raw);
                req.dossier
                    .auxiliary_policy
                    .mappings
                    .get(&supplier_key)
                    .cloned()
            })
            .unwrap_or_default();

        if use_xe {
            if aux_acc.is_empty() {
                g3_errors.push("auxiliary_account required for X/E schedule lines".into());
            }
            push_if_nonzero(
                &mut movement_lines,
                col_acc,
                'X',
                &aux_acc,
                &due_date,
                collective_side,
                gross,
            );
            let mut sched_sum = Decimal::ZERO;
            for sched in &req.schedule_lines {
                match Decimal::parse(&sched.amount) {
                    Ok(a) => {
                        let rounded = a.rescale(scale, rounding);
                        sched_sum = sched_sum.checked_add(rounded).unwrap_or(sched_sum);
                        let sd = sched
                            .due_date
                            .as_deref()
                            .and_then(format_jjmmaa)
                            .unwrap_or_else(|| due_date.clone());
                        push_if_nonzero(
                            &mut movement_lines,
                            col_acc,
                            'E',
                            &aux_acc,
                            &sd,
                            collective_side,
                            rounded,
                        );
                    }
                    Err(e) => g3_errors.push(format!("invalid schedule line amount: {e}")),
                }
            }
            if !sched_sum.eq_value(gross.rescale(scale, rounding)) {
                g3_errors.push(format!(
                    "X/E consistency error: sum of E lines ({}) does not equal X line ({})",
                    sched_sum.to_canonical_string(scale, rounding),
                    gross.to_canonical_string(scale, rounding),
                ));
            }
        } else {
            let acct_type = if !aux_acc.is_empty()
                && req.dossier.auxiliary_policy.enabled
                && req.dossier.auxiliary_policy.verified_xe_import
            {
                'X'
            } else {
                'G'
            };
            push_if_nonzero(
                &mut movement_lines,
                col_acc,
                acct_type,
                if acct_type == 'X' { &aux_acc } else { "" },
                &due_date,
                collective_side,
                gross,
            );
        }
    }

    // Balance check: sum(D) == sum(C) excluding E (schedule) lines.
    let mut total_debit = Decimal::from_units(0, scale);
    let mut total_credit = Decimal::from_units(0, scale);
    for line in &movement_lines {
        if line.account_type == 'E' {
            continue;
        }
        if let Ok(amt) = Decimal::parse(&line.amount) {
            if line.side == 'D' {
                total_debit = total_debit.checked_add(amt).unwrap_or(total_debit);
            } else if line.side == 'C' {
                total_credit = total_credit.checked_add(amt).unwrap_or(total_credit);
            }
        }
    }
    if movement_lines.is_empty() {
        g3_errors.push("voucher produced no non-zero movement lines".into());
    } else if !total_debit.eq_value(total_credit) {
        g3_errors.push(format!(
            "unbalanced voucher: total debit {} != total credit {}",
            total_debit.to_canonical_string(scale, rounding),
            total_credit.to_canonical_string(scale, rounding),
        ));
    }

    gate_results.push(finish_gate(
        GateName::AccountingBalanceAndControl,
        g3_errors,
        g3_warnings,
        &mut warnings,
    ));

    // -------------------------------------------------------------------------
    // Gate 4: Accountant approval
    // -------------------------------------------------------------------------
    let mut g4_errors = Vec::new();
    for needed in &pending_approvals_needed {
        if find_valid_approval(&req.approvals, needed).is_none() {
            g4_errors.push(format!(
                "missing explicit accountant approval for '{needed}'"
            ));
        }
    }
    let g4_outcome = if !g4_errors.is_empty() {
        GateOutcome::Failed
    } else {
        GateOutcome::Passed
    };
    gate_results.push(GateResult {
        gate: GateName::AccountantApproval,
        outcome: g4_outcome,
        messages: g4_errors,
    });

    // -------------------------------------------------------------------------
    // Gate 5: Fixed-width 138-character and encoding checks
    // -------------------------------------------------------------------------
    let mut g5_errors = Vec::new();
    let mut rendered_pnm: Option<String> = None;
    let mut rendered_bytes: Option<Vec<u8>> = None;

    let prior_failed = gate_results
        .iter()
        .any(|g| g.outcome == GateOutcome::Failed);

    if !prior_failed {
        match render_pnm_138(&req.dossier, &movement_lines) {
            Ok((text, bytes)) => {
                // Verify every movement line is exactly 138 characters and 138 encoded bytes.
                for (idx, line) in text.split(profile.line_ending.as_str()).enumerate() {
                    if idx == 0 {
                        // Header line
                        if let Err(e) = validate_sage_header(line, profile.code_page) {
                            g5_errors.push(e);
                        }
                    } else if !line.is_empty() {
                        let chars = line.chars().count();
                        let blen = profile.code_page.encode(line).map(|b| b.len()).unwrap_or(0);
                        if chars != PNM_LINE_WIDTH || blen != PNM_LINE_WIDTH {
                            g5_errors.push(format!(
                                "movement line {idx} width mismatch: {chars} chars / {blen} bytes (expected {PNM_LINE_WIDTH})"
                            ));
                        }
                    }
                }
                if g5_errors.is_empty() {
                    rendered_pnm = Some(text);
                    rendered_bytes = Some(bytes);
                }
            }
            Err(e) => g5_errors.push(e),
        }
    } else {
        g5_errors.push("skipped due to earlier gate failure".into());
    }

    let g5_outcome = if !g5_errors.is_empty() {
        GateOutcome::Failed
    } else {
        GateOutcome::Passed
    };
    gate_results.push(GateResult {
        gate: GateName::FixedWidthAndEncoding,
        outcome: g5_outcome,
        messages: g5_errors,
    });

    // Determine final status: ready_to_import is IMPOSSIBLE while verified_138_profile is false.
    let any_failed = gate_results
        .iter()
        .any(|g| g.outcome == GateOutcome::Failed);
    let status = if any_failed {
        ExportStatus::Blocked
    } else if !profile.verified_138_profile {
        ExportStatus::SandboxOnly
    } else {
        ExportStatus::ReadyToImport
    };

    let pnm_sha256 = rendered_bytes.as_deref().map(sha256_hex);
    let pnm_bytes_len = rendered_bytes.as_ref().map(|b| b.len());

    let treatment_log = TreatmentLog {
        schema_version: CURRENT_SCHEMA_VERSION,
        attempt_id: attempt_id.clone(),
        timestamp_utc,
        cabinet_id: req.cabinet.cabinet_id.clone(),
        dossier_id: req.dossier.dossier_id.clone(),
        rule_set_version: req.dossier.pinned_rule_set_version.clone(),
        source_reference: req.source_reference.clone(),
        supplier_match_state,
        dossier_selection_state,
        supplier_matricule_redacted: req
            .extraction
            .supplier_matricule_fiscal
            .as_deref()
            .map(redact_pii),
        supplier_name_redacted: req.extraction.supplier_name.as_deref().map(redact_pii),
        selected_rule_ids,
        selected_accounts,
        timbre_source,
        timbre_amount: timbre_amount
            .map(|d| d.to_canonical_string(profile.fraction_digits, req.dossier.rounding_mode)),
        gate_results,
        warnings,
        approvals: req.approvals.clone(),
        pnm_sha256: pnm_sha256.clone(),
        verified_138_profile: profile.verified_138_profile,
        status,
    };

    ExportResult {
        status,
        attempt_id,
        pnm_text: if status == ExportStatus::Blocked {
            None
        } else {
            rendered_pnm
        },
        pnm_bytes: if status == ExportStatus::Blocked {
            None
        } else {
            rendered_bytes
        },
        pnm_bytes_len: if status == ExportStatus::Blocked {
            None
        } else {
            pnm_bytes_len
        },
        pnm_sha256: if status == ExportStatus::Blocked {
            None
        } else {
            pnm_sha256
        },
        lines: movement_lines,
        treatment_log,
    }
}

/// Atomically writes the treatment log JSON and (when emitted) the `.pnm` file,
/// correlated by `attempt_id`.
pub fn write_export_artifacts(
    result: &ExportResult,
    output_dir: &Path,
) -> Result<WrittenArtifacts, String> {
    if !is_safe_id(&result.attempt_id) {
        return Err(format!(
            "unsafe attempt_id '{}': must be non-empty ASCII alphanumeric, '-', or '_'",
            result.attempt_id
        ));
    }

    let pnm_path = if let Some(ref bytes) = result.pnm_bytes {
        let path = output_dir.join(format!("{}.pnm", result.attempt_id));
        write_atomic_bytes(&path, bytes)?;
        Some(path)
    } else if let Some(ref text) = result.pnm_text {
        let path = output_dir.join(format!("{}.pnm", result.attempt_id));
        write_atomic_bytes(&path, text.as_bytes())?;
        Some(path)
    } else {
        None
    };

    let log_path = output_dir.join(format!("{}.treatment.json", result.attempt_id));
    let log_bytes = serde_json::to_vec_pretty(&result.treatment_log)
        .map_err(|e| format!("failed to serialize treatment log: {e}"))?;
    write_atomic_bytes(&log_path, &log_bytes)?;

    Ok(WrittenArtifacts {
        attempt_id: result.attempt_id.clone(),
        pnm_path,
        treatment_log_path: log_path,
    })
}

fn resolve_journal_code(req: &ExportRequest) -> String {
    let key = CompanyDossier::mapping_key(req.voucher_kind.direction(), req.voucher_kind);
    if let Some(code) = req.dossier.journal_overrides.get(&key) {
        return code.clone();
    }
    match req.voucher_kind.direction() {
        Direction::Sale => req.cabinet.sale_defaults.journal_code.clone(),
        Direction::Purchase => req.cabinet.purchase_defaults.journal_code.clone(),
    }
}

fn resolve_piece_type(req: &ExportRequest) -> VoucherKind {
    let key = CompanyDossier::mapping_key(req.voucher_kind.direction(), req.voucher_kind);
    if let Some(&kind) = req.dossier.piece_overrides.get(&key) {
        return kind;
    }
    match req.voucher_kind {
        VoucherKind::FC => req.cabinet.sale_defaults.invoice_piece_type,
        VoucherKind::AC => req.cabinet.sale_defaults.credit_note_piece_type,
        VoucherKind::FF => req.cabinet.purchase_defaults.invoice_piece_type,
        VoucherKind::AF => req.cabinet.purchase_defaults.credit_note_piece_type,
    }
}

enum RuleLookup<'a> {
    Resolved(&'a TunisiaRule, Decimal),
    Pending(String),
    NotApplicable,
}

fn resolve_stamp_rule<'a>(
    cabinet: &'a CabinetSpec,
    pinned_version: Option<&str>,
    eval_date: Option<&str>,
    voucher_kind: VoucherKind,
) -> RuleLookup<'a> {
    let Some(date) = eval_date else {
        return RuleLookup::Pending("no evaluation or document date available".into());
    };
    let candidates: Vec<&TunisiaRule> = cabinet
        .reference_rules
        .iter()
        .filter(|r| r.kind == "stamp_duty" && r.jurisdiction == "TN")
        .filter(|r| r.status == RuleStatus::Approved)
        .filter(|r| match pinned_version {
            Some(v) => r.rule_set_version == v,
            None => true,
        })
        .filter(|r| {
            r.eligible_voucher_kinds.is_empty() || r.eligible_voucher_kinds.contains(&voucher_kind)
        })
        .filter(|r| is_date_in_range(date, &r.effective_from, r.effective_to.as_deref()))
        .collect();

    match candidates.len() {
        0 => {
            if cabinet
                .reference_rules
                .iter()
                .any(|r| r.kind == "stamp_duty" && r.jurisdiction == "TN")
            {
                RuleLookup::Pending(format!("no active approved rule for date '{date}'"))
            } else {
                RuleLookup::NotApplicable
            }
        }
        1 => match Decimal::parse(&candidates[0].value) {
            Ok(val) => RuleLookup::Resolved(candidates[0], val),
            Err(e) => RuleLookup::Pending(format!("invalid rule value: {e}")),
        },
        _ => RuleLookup::Pending(format!(
            "ambiguous stamp rules ({} matching rules for date '{date}')",
            candidates.len()
        )),
    }
}

fn is_date_in_range(date: &str, from: &str, to: Option<&str>) -> bool {
    let d = normalize_iso_date(date);
    let f = normalize_iso_date(from);
    let (Some(d), Some(f)) = (d, f) else {
        return false;
    };
    if d < f {
        return false;
    }
    if let Some(t_raw) = to {
        let Some(t) = normalize_iso_date(t_raw) else {
            return false;
        };
        if d > t {
            return false;
        }
    }
    true
}

fn normalize_iso_date(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.len() == 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' {
        return Some(s.to_string());
    }
    if s.len() == 10 && s.as_bytes()[2] == b'/' && s.as_bytes()[5] == b'/' {
        let parts: Vec<&str> = s.split('/').collect();
        if parts.len() == 3 {
            return Some(format!("{}-{}-{}", parts[2], parts[1], parts[0]));
        }
    }
    None
}

fn format_jjmmaa(raw: &str) -> Option<String> {
    let iso = normalize_iso_date(raw)?;
    let parts: Vec<&str> = iso.split('-').collect();
    if parts.len() != 3 || parts[0].len() != 4 {
        return None;
    }
    Some(format!("{}{}{}", parts[2], parts[1], &parts[0][2..4]))
}

fn parse_required_decimal(raw: Option<&str>, name: &str, errors: &mut Vec<String>) -> Option<Decimal> {
    match raw {
        Some(s) if !s.trim().is_empty() => match Decimal::parse(s) {
            Ok(v) => Some(v),
            Err(e) => {
                errors.push(format!("invalid {name}: {e}"));
                None
            }
        },
        _ => {
            errors.push(format!("missing {name}"));
            None
        }
    }
}

/// Returns the sum of the VAT bases when the numbers prove that the printed HT
/// includes the stamp duty (HT - stamp == sum of bases); otherwise the HT as is.
fn net_without_stamp(net: Decimal, stamp: Decimal, lines: &[crate::model::VatLine]) -> Decimal {
    if stamp.is_zero() || lines.is_empty() {
        return net;
    }
    let mut bases = Decimal::ZERO;
    for line in lines {
        let Some(Ok(base)) = line.base.as_deref().map(Decimal::parse) else {
            return net;
        };
        let Ok(sum) = bases.checked_add(base) else {
            return net;
        };
        bases = sum;
    }
    match net.checked_sub(stamp) {
        Ok(ht) if ht.eq_value(bases) => bases,
        _ => net,
    }
}

fn build_label(req: &ExportRequest) -> String {
    let doc_num = req.extraction.document_number.as_deref().unwrap_or("").trim();
    let supplier = req.extraction.supplier_name.as_deref().unwrap_or("").trim();
    if supplier.is_empty() {
        format!("{} {doc_num}", req.voucher_kind.as_str())
    } else {
        format!("{} {doc_num} {supplier}", req.voucher_kind.as_str())
    }
}

fn pad_right_fixed(value: &str, width: usize) -> String {
    let clean: String = value.chars().filter(|c| !matches!(c, '\r' | '\n')).collect();
    let truncated: String = clean.chars().take(width).collect();
    let len = truncated.chars().count();
    format!("{truncated}{}", " ".repeat(width.saturating_sub(len)))
}

fn render_pnm_138(
    dossier: &CompanyDossier,
    lines: &[MovementLine],
) -> Result<(String, Vec<u8>), String> {
    let profile = &dossier.serialization_profile;
    let eol = profile.line_ending.as_str();
    let mut out = String::new();

    validate_sage_header(&dossier.sage_header_name, profile.code_page)?;
    out.push_str(&dossier.sage_header_name);
    out.push_str(eol);

    for line in lines {
        let amount = Decimal::parse(&line.amount)?;
        let amt_field = amount.format_fixed_width(
            20,
            profile.fraction_digits,
            profile.decimal_separator,
            dossier.rounding_mode,
            profile.sign_format,
            profile.padding_format,
        )?;

        let mut row = String::with_capacity(PNM_LINE_WIDTH);
        row.push_str(&pad_right_fixed(&line.journal_code, 3)); // 1..=3
        row.push_str(&pad_right_fixed(&line.piece_date, 6)); // 4..=9
        row.push_str(&pad_right_fixed(line.piece_type.as_str(), 2)); // 10..=11
        row.push_str(&pad_right_fixed(&line.general_account, 13)); // 12..=24
        row.push(line.account_type); // 25
        row.push_str(&pad_right_fixed(&line.auxiliary_account, 13)); // 26..=38
        row.push_str(&pad_right_fixed(&line.reference, 13)); // 39..=51
        row.push_str(&pad_right_fixed(&line.label, 25)); // 52..=76
        row.push(line.payment_mode); // 77
        row.push_str(&pad_right_fixed(&line.due_date, 6)); // 78..=83
        row.push(line.side); // 84
        row.push_str(&amt_field); // 85..=104
        row.push(line.entry_type.as_char()); // 105
        row.push_str(&" ".repeat(7)); // 106..=112 Numéro de pièce (unused)
        row.push_str(&" ".repeat(26)); // 113..=138 Reserved (spaces)

        if row.chars().count() != PNM_LINE_WIDTH {
            return Err(format!(
                "internal layout error: movement line has {} chars instead of {PNM_LINE_WIDTH}",
                row.chars().count()
            ));
        }

        out.push_str(&row);
        out.push_str(eol);
    }

    let bytes = profile.code_page.encode(&out)?;
    Ok((out, bytes))
}

/// Masks PII values in treatment logs while leaving a short audit hint.
pub fn redact_pii(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 3 {
        return "***".into();
    }
    let tail: String = chars[chars.len() - 2..].iter().collect();
    format!("***{tail}")
}

fn next_attempt_id() -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = ATTEMPT_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("pnm-{ts}-{seq}")
}

fn find_valid_approval<'a>(approvals: &'a [ApprovalRecord], scope: &str) -> Option<&'a ApprovalRecord> {
    approvals
        .iter()
        .find(|a| a.scope == scope && !a.approved_by.trim().is_empty() && !a.reason.trim().is_empty())
}

fn finish_gate(
    gate: GateName,
    errors: Vec<String>,
    gate_warnings: Vec<String>,
    all_warnings: &mut Vec<String>,
) -> GateResult {
    let outcome = if !errors.is_empty() {
        GateOutcome::Failed
    } else if !gate_warnings.is_empty() {
        GateOutcome::Warning
    } else {
        GateOutcome::Passed
    };
    let mut messages = errors;
    messages.extend(gate_warnings.clone());
    all_warnings.extend(gate_warnings);
    GateResult {
        gate,
        outcome,
        messages,
    }
}

fn now_utc_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let hour = sod / 3_600;
    let min = (sod % 3_600) / 60;
    let sec = sod % 60;

    // Howard Hinnant's civil_from_days (UTC Gregorian calendar).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

#[cfg(test)]
mod stamp_tests {
    use super::*;
    use crate::model::VatLine;

    #[test]
    fn removes_stamp_only_when_the_bases_prove_it() {
        let d = |v| Decimal::parse(v).unwrap();
        let line = |b: &str| VatLine { base: Some(b.into()), ..Default::default() };
        let lines = [line("113,193"), line("1 297,009")];
        for (printed, booked) in [("1411.202", "1410.202"), ("1410.202", "1410.202"), ("1500", "1500")] {
            assert!(net_without_stamp(d(printed), d("1"), &lines).eq_value(d(booked)));
        }
    }
}