use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

use crate::money::{PaddingFormat, RoundingMode, SignFormat};

pub const CURRENT_SCHEMA_VERSION: u32 = 1;
pub const SAGE_HEADER_MAX_LEN: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Purchase,
    Sale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum VoucherKind {
    FF,
    AF,
    FC,
    AC,
}

impl VoucherKind {
    pub fn as_str(self) -> &'static str {
        match self {
            VoucherKind::FF => "FF",
            VoucherKind::AF => "AF",
            VoucherKind::FC => "FC",
            VoucherKind::AC => "AC",
        }
    }

    pub fn direction(self) -> Direction {
        match self {
            VoucherKind::FF | VoucherKind::AF => Direction::Purchase,
            VoucherKind::FC | VoucherKind::AC => Direction::Sale,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryType {
    N,
    A,
    S,
}

impl Default for EntryType {
    fn default() -> Self {
        Self::N
    }
}

impl EntryType {
    pub fn as_char(self) -> char {
        match self {
            EntryType::N => 'N',
            EntryType::A => 'A',
            EntryType::S => 'S',
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodePage {
    Utf8,
    Iso88591,
    Windows1252,
}

impl Default for CodePage {
    fn default() -> Self {
        Self::Windows1252
    }
}

impl CodePage {
    pub fn encode(self, text: &str) -> Result<Vec<u8>, String> {
        match self {
            CodePage::Utf8 => Ok(text.as_bytes().to_vec()),
            CodePage::Iso88591 => {
                let mut out = Vec::with_capacity(text.len());
                for ch in text.chars() {
                    let cp = ch as u32;
                    if cp <= 0xFF {
                        out.push(cp as u8);
                    } else {
                        return Err(format!("character '{ch}' (U+{cp:04X}) cannot be encoded in iso_8859_1"));
                    }
                }
                Ok(out)
            }
            CodePage::Windows1252 => {
                let mut out = Vec::with_capacity(text.len());
                for ch in text.chars() {
                    let cp = ch as u32;
                    if cp <= 0x7F || (0xA0..=0xFF).contains(&cp) {
                        out.push(cp as u8);
                    } else if let Some(b) = unicode_to_cp1252_special(ch) {
                        out.push(b);
                    } else {
                        return Err(format!("character '{ch}' (U+{cp:04X}) cannot be encoded in windows_1252"));
                    }
                }
                Ok(out)
            }
        }
    }
}

fn unicode_to_cp1252_special(ch: char) -> Option<u8> {
    Some(match ch {
        '\u{20AC}' => 0x80, // €
        '\u{201A}' => 0x82,
        '\u{0192}' => 0x83,
        '\u{201E}' => 0x84,
        '\u{2026}' => 0x85,
        '\u{2020}' => 0x86,
        '\u{2021}' => 0x87,
        '\u{02C6}' => 0x88,
        '\u{2030}' => 0x89,
        '\u{0160}' => 0x8A,
        '\u{2039}' => 0x8B,
        '\u{0152}' => 0x8C,
        '\u{017D}' => 0x8E,
        '\u{2018}' => 0x91,
        '\u{2019}' => 0x92,
        '\u{201C}' => 0x93,
        '\u{201D}' => 0x94,
        '\u{2022}' => 0x95,
        '\u{2013}' => 0x96,
        '\u{2014}' => 0x97,
        '\u{02DC}' => 0x98,
        '\u{2122}' => 0x99,
        '\u{0161}' => 0x9A,
        '\u{203A}' => 0x9B,
        '\u{0153}' => 0x9C,
        '\u{017E}' => 0x9E,
        '\u{0178}' => 0x9F,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineEnding {
    Crlf,
    Lf,
}

impl Default for LineEnding {
    fn default() -> Self {
        Self::Crlf
    }
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Crlf => "\r\n",
            LineEnding::Lf => "\n",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SerializationProfile {
    pub profile_id: String,
    pub code_page: CodePage,
    pub decimal_separator: char,
    pub fraction_digits: u8,
    pub sign_format: SignFormat,
    pub padding_format: PaddingFormat,
    pub line_ending: LineEnding,
    #[serde(default)]
    pub entry_type: EntryType,
    #[serde(default)]
    pub verified_entry_types: Vec<EntryType>,
    /// MUST remain false until a sanitized 138-char Tunisia fixture and treatment log are verified.
    #[serde(default)]
    pub verified_138_profile: bool,
    pub verification_reference: Option<String>,
}

impl Default for SerializationProfile {
    fn default() -> Self {
        Self {
            profile_id: "tn_138_pending_v1".into(),
            code_page: CodePage::Windows1252,
            decimal_separator: '.',
            fraction_digits: 3,
            sign_format: SignFormat::Unsigned,
            padding_format: PaddingFormat::LeftSpace,
            line_ending: LineEnding::Crlf,
            entry_type: EntryType::N,
            verified_entry_types: vec![EntryType::N],
            verified_138_profile: false,
            verification_reference: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleStatus {
    Approved,
    Pending,
    Deprecated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TunisiaRule {
    pub rule_id: String,
    pub rule_set_version: String,
    pub kind: String,
    pub jurisdiction: String,
    pub status: RuleStatus,
    pub effective_from: String,
    pub effective_to: Option<String>,
    pub value: String,
    pub source_reference: String,
    #[serde(default)]
    pub eligible_voucher_kinds: Vec<VoucherKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalPieceDefaults {
    pub journal_code: String,
    pub invoice_piece_type: VoucherKind,
    pub credit_note_piece_type: VoucherKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CabinetSpec {
    pub schema_version: u32,
    pub cabinet_id: String,
    pub cabinet_name: String,
    pub sale_defaults: JournalPieceDefaults,
    pub purchase_defaults: JournalPieceDefaults,
    #[serde(default)]
    pub reference_rules: Vec<TunisiaRule>,
}

impl Default for CabinetSpec {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            cabinet_id: "default_cabinet".into(),
            cabinet_name: "Cabinet Template".into(),
            sale_defaults: JournalPieceDefaults {
                journal_code: "VT".into(),
                invoice_piece_type: VoucherKind::FC,
                credit_note_piece_type: VoucherKind::AC,
            },
            purchase_defaults: JournalPieceDefaults {
                journal_code: "ACH".into(),
                invoice_piece_type: VoucherKind::FF,
                credit_note_piece_type: VoucherKind::AF,
            },
            reference_rules: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VatAccounts {
    pub deductible_19: Option<String>,
    pub deductible_13: Option<String>,
    pub deductible_7: Option<String>,
    pub collected_19: Option<String>,
    pub collected_13: Option<String>,
    pub collected_7: Option<String>,
}

impl VatAccounts {
    pub fn select(&self, direction: Direction, rate: &str) -> Option<&str> {
        let normalized = rate.trim().trim_end_matches('%').trim();
        let int_rate = normalized
            .split(['.', ','])
            .next()
            .unwrap_or(normalized)
            .trim();
        match (direction, int_rate) {
            (Direction::Purchase, "19") => self.deductible_19.as_deref(),
            (Direction::Purchase, "13") => self.deductible_13.as_deref(),
            (Direction::Purchase, "7") => self.deductible_7.as_deref(),
            (Direction::Sale, "19") => self.collected_19.as_deref(),
            (Direction::Sale, "13") => self.collected_13.as_deref(),
            (Direction::Sale, "7") => self.collected_7.as_deref(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectiveAccounts {
    pub supplier_401: Option<String>,
    pub customer_411: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuxiliaryPolicy {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub xe_enabled: bool,
    #[serde(default)]
    pub verified_xe_import: bool,
    #[serde(default)]
    pub mappings: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StampPolicy {
    pub override_amount: Option<String>,
    pub override_reason: Option<String>,
    #[serde(default)]
    pub eligible_voucher_kinds: Vec<VoucherKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompanyDossier {
    pub schema_version: u32,
    pub dossier_id: String,
    pub display_name: String,
    pub sage_header_name: String,
    pub fiscal_matricule: String,
    pub pinned_rule_set_version: Option<String>,
    pub pinned_effective_date: Option<String>,
    #[serde(default)]
    pub journal_overrides: BTreeMap<String, String>,
    #[serde(default)]
    pub piece_overrides: BTreeMap<String, VoucherKind>,
    #[serde(default)]
    pub vat_accounts: VatAccounts,
    #[serde(default)]
    pub collective_accounts: CollectiveAccounts,
    pub stamp_duty_account: Option<String>,
    /// Keyed by `"{direction}:{kind}"`, e.g. `"purchase:FF"`, `"sale:FC"`.
    #[serde(default)]
    pub expense_accounts: BTreeMap<String, String>,
    /// Optional fallback accounts keyed by `"{direction}:{kind}"`; using one requires approval.
    #[serde(default)]
    pub fallback_accounts: BTreeMap<String, String>,
    #[serde(default)]
    pub auxiliary_policy: AuxiliaryPolicy,
    #[serde(default)]
    pub stamp_policy: StampPolicy,
    pub rounding_mode: RoundingMode,
    #[serde(default)]
    pub serialization_profile: SerializationProfile,
}

impl CompanyDossier {
    pub fn mapping_key(direction: Direction, kind: VoucherKind) -> String {
        let dir = match direction {
            Direction::Purchase => "purchase",
            Direction::Sale => "sale",
        };
        format!("{dir}:{}", kind.as_str())
    }
}

/// Normalizes a Tunisian fiscal matricule for exact matching and duplicate detection.
/// Keeps uppercase ASCII alphanumeric characters only.
pub fn normalize_matricule(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Computes Levenshtein edit distance between two ASCII strings.
pub fn levenshtein(a: &str, b: &str) -> usize {
    let a_bytes = a.as_bytes();
    let b_bytes = b.as_bytes();
    if a_bytes.is_empty() {
        return b_bytes.len();
    }
    if b_bytes.is_empty() {
        return a_bytes.len();
    }
    let mut prev: Vec<usize> = (0..=b_bytes.len()).collect();
    let mut curr = vec![0; b_bytes.len() + 1];
    for (i, &ca) in a_bytes.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b_bytes.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            curr[j + 1] = (prev[j + 1] + 1)
                .min(curr[j] + 1)
                .min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b_bytes.len()]
}

pub fn validate_sage_header(header: &str, code_page: CodePage) -> Result<Vec<u8>, String> {
    if header.contains('\r') || header.contains('\n') {
        return Err("sage_header_name must not contain CR or LF characters".into());
    }
    if header.trim().is_empty() {
        return Err("sage_header_name must not be empty".into());
    }
    let char_count = header.chars().count();
    if char_count > SAGE_HEADER_MAX_LEN {
        return Err(format!(
            "sage_header_name exceeds {SAGE_HEADER_MAX_LEN} characters (got {char_count})"
        ));
    }
    let encoded = code_page.encode(header)?;
    if encoded.len() > SAGE_HEADER_MAX_LEN {
        return Err(format!(
            "sage_header_name exceeds {SAGE_HEADER_MAX_LEN} encoded bytes (got {})",
            encoded.len()
        ));
    }
    Ok(encoded)
}

pub fn app_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(dir) = std::env::var_os("APPDATA") {
            return PathBuf::from(dir).join("coKampta");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("coKampta");
        }
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(xdg).join("cokampta");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("cokampta");
    }
    PathBuf::from(".cokampta")
}

pub fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;

    let mut tmp = NamedTempFile::new_in(parent)
        .map_err(|e| format!("failed to create temp file in {}: {e}", parent.display()))?;
    tmp.write_all(bytes)
        .map_err(|e| format!("failed to write temp file: {e}"))?;
    tmp.as_file()
        .sync_all()
        .map_err(|e| format!("failed to sync temp file: {e}"))?;
    tmp.persist(path)
        .map_err(|e| format!("failed to atomically persist {}: {}", path.display(), e.error))?;
    Ok(())
}

pub fn save_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(value)
        .map_err(|e| format!("failed to serialize JSON: {e}"))?;
    write_atomic_bytes(path, &json)
}

pub fn load_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| format!("failed to parse JSON from {}: {e}", path.display()))
}

/// Validates that a dossier's `sage_header_name` is unique across a list of dossiers.
pub fn find_duplicate_headers<'a>(dossiers: &'a [CompanyDossier], target: &CompanyDossier) -> Vec<&'a str> {
    let target_header = target.sage_header_name.trim().to_ascii_lowercase();
    dossiers
        .iter()
        .filter(|d| d.dossier_id != target.dossier_id)
        .filter(|d| d.sage_header_name.trim().to_ascii_lowercase() == target_header)
        .map(|d| d.dossier_id.as_str())
        .collect()
}
