use std::collections::BTreeMap;

use coKampta::config::{
    CURRENT_SCHEMA_VERSION, CabinetSpec, CompanyDossier, ConfigStore, ExportStatus,
    SerializationProfile, StoreError,
};
use coKampta::money::RoundingMode;

fn sample_dossier(id: &str, header: &str, mf: &str) -> CompanyDossier {
    CompanyDossier {
        schema_version: CURRENT_SCHEMA_VERSION,
        dossier_id: id.into(),
        display_name: format!("Display Name For {id} (Long UI Label Exceeding 30 Chars)"),
        sage_header_name: header.into(),
        fiscal_matricule: mf.into(),
        pinned_rule_set_version: None,
        pinned_effective_date: None,
        journal_overrides: BTreeMap::new(),
        piece_overrides: BTreeMap::new(),
        vat_accounts: Default::default(),
        collective_accounts: Default::default(),
        stamp_duty_account: None,
        expense_accounts: BTreeMap::new(),
        fallback_accounts: BTreeMap::new(),
        auxiliary_policy: Default::default(),
        stamp_policy: Default::default(),
        rounding_mode: RoundingMode::HalfUp,
        serialization_profile: SerializationProfile::default(),
    }
}

#[test]
fn empty_store_reports_sandbox_only_and_loads_valid_cabinet() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path().to_path_buf());

    let initial = store.status();
    assert!(!initial.cabinet_loaded);
    assert_eq!(initial.dossier_count, 0);
    assert!(!initial.any_verified_138_profile);
    assert_eq!(initial.pnm_capability, ExportStatus::SandboxOnly);

    let mut bad_cabinet = CabinetSpec::default();
    bad_cabinet.schema_version = 99;
    assert!(matches!(
        store.save_cabinet(&bad_cabinet),
        Err(StoreError::Validation(_))
    ));

    let cabinet = CabinetSpec::default();
    store.save_cabinet(&cabinet).unwrap();
    let loaded = store.load_cabinet().unwrap();
    assert_eq!(loaded, cabinet);

    let after = store.status();
    assert!(after.cabinet_loaded);
    assert_eq!(after.cabinet_id.as_deref(), Some("default_cabinet"));
    assert_eq!(after.pnm_capability, ExportStatus::SandboxOnly);
}

#[test]
fn malformed_cabinet_json_is_reported_in_load_and_status() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path().to_path_buf());
    std::fs::write(dir.path().join("cabinet.json"), "{not valid json").unwrap();

    assert!(matches!(store.load_cabinet(), Err(StoreError::Validation(_))));
    let status = store.status();
    assert!(!status.cabinet_loaded);
    assert_eq!(status.pnm_capability, ExportStatus::Blocked);
    assert!(status.warnings.iter().any(|w| w.contains("cabinet error")));
}

#[test]
fn dossier_reads_validate_schema_and_require_verification_reference() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path().to_path_buf());
    let dossiers_dir = dir.path().join("dossiers");
    std::fs::create_dir_all(&dossiers_dir).unwrap();

    // Corrupt dossier JSON surfaces as Validation error and marks status blocked.
    std::fs::write(dossiers_dir.join("dos_corrupt.json"), "{bad").unwrap();
    assert!(matches!(store.get_dossier("dos_corrupt"), Err(StoreError::Validation(_))));
    assert!(matches!(store.list_dossiers(), Err(StoreError::Validation(_))));
    assert_eq!(store.status().pnm_capability, ExportStatus::Blocked);
    std::fs::remove_file(dossiers_dir.join("dos_corrupt.json")).unwrap();

    // Claiming verified_138_profile=true without verification_reference is rejected.
    let mut unreferenced = sample_dossier("dos_ver", "VERIFIED CO", "1234567/A/M/000");
    unreferenced.serialization_profile.verified_138_profile = true;
    unreferenced.serialization_profile.verification_reference = None;
    assert!(matches!(
        store.create_dossier(&unreferenced),
        Err(StoreError::Validation(_))
    ));
}

#[test]
fn dossier_crud_validates_headers_uniqueness_and_display_independence() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::new(dir.path().to_path_buf());

    // Reject CR/LF header
    let bad_crlf = sample_dossier("d_bad", "BAD\r\nHEADER", "1111111/A/M/000");
    assert!(matches!(
        store.create_dossier(&bad_crlf),
        Err(StoreError::Validation(_))
    ));

    // Reject >30 char header
    let bad_len = sample_dossier("d_len", "1234567890123456789012345678901", "1111111/A/M/000");
    assert!(matches!(
        store.create_dossier(&bad_len),
        Err(StoreError::Validation(_))
    ));

    // Reject unsafe dossier_id
    let bad_id = sample_dossier("../escape", "SAFE HEADER", "1111111/A/M/000");
    assert!(matches!(
        store.create_dossier(&bad_id),
        Err(StoreError::Validation(_))
    ));

    // Create valid dossier (long display_name stays independent from short sage_header_name)
    let alpha = sample_dossier("dos_alpha", "ALPHA SARL", "1234567/A/M/000");
    store.create_dossier(&alpha).unwrap();
    assert!(matches!(
        store.create_dossier(&alpha),
        Err(StoreError::Conflict(_))
    ));

    // Reject duplicate header
    let dup_hdr = sample_dossier("dos_beta", "alpha sarl", "9999999/Z/M/000");
    assert!(matches!(
        store.create_dossier(&dup_hdr),
        Err(StoreError::Validation(_))
    ));

    // Reject duplicate normalized matricule
    let dup_mf = sample_dossier("dos_gamma", "GAMMA SARL", "1234567am000");
    assert!(matches!(
        store.create_dossier(&dup_mf),
        Err(StoreError::Validation(_))
    ));

    // Update existing dossier
    let mut updated = store.get_dossier("dos_alpha").unwrap();
    assert!(updated.display_name.len() > 30);
    updated.sage_header_name = "ALPHA TUNISIE".into();
    store.update_dossier("dos_alpha", &updated).unwrap();

    let all = store.list_dossiers().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].sage_header_name, "ALPHA TUNISIE");
}
