use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
pub struct ApiError {
    pub error: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct InvoiceExtraction {
    pub document_type: Option<String>,
    pub document_number: Option<String>,
    pub document_date: Option<String>,
    pub due_date: Option<String>,
    pub currency: Option<String>,
    pub supplier_name: Option<String>,
    pub supplier_matricule_fiscal: Option<String>,
    pub net_total: Option<String>,
    pub vat_total: Option<String>,
    pub stamp_duty: Option<String>,
    pub gross_total: Option<String>,
    pub vat_breakdown: Vec<VatLine>,
    pub source: SourceEvidence,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct VatLine {
    pub rate: Option<String>,
    pub base: Option<String>,
    pub amount: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct SourceEvidence {
    pub pages: Vec<PageEvidence>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct PageEvidence {
    pub page: usize,
    pub note: String,
}
