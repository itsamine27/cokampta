use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};

use crate::model::{InvoiceExtraction, PageEvidence};

#[derive(Debug, Serialize)]
struct OllamaRequest {
    model: String,
    prompt: String,
    images: Vec<String>,
    stream: bool,
    format: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct OllamaResponse {
    response: String,
}

const EXTRACTION_PROMPT: &str = r#"You are transcribing a photographed Tunisian invoice or supplier credit note (French and/or Arabic).
Return only JSON matching this shape:
{
  "documentType": null,
  "documentNumber": null,
  "documentDate": null,
  "dueDate": null,
  "currency": "TND",
  "supplierName": null,
  "supplierMatriculeFiscal": null,
  "netTotal": null,
  "vatTotal": null,
  "stampDuty": null,
  "grossTotal": null,
  "vatBreakdown": [
    {"rate": null, "base": null, "amount": null},
    {"rate": null, "base": null, "amount": null}
  ],
  "source": {"pages": [{"page": 1, "note": ""}]},
  "warnings": []
}

GENERAL
- Copy only what is printed. Never calculate, guess or complete a number.
- All values are strings or null. Amounts have digits and separators only: remove "TND", "DT", "DNT".
- documentDate and dueDate use DD/MM/YYYY.
- The supplier is the company that issued the invoice, not the client. Take its matricule (MF) from the supplier's block, never the client's.
- Ignore handwriting, stamps, and any other paper visible around the invoice.

VAT TABLE (columns such as "Base TVA", "Taux", "Montant TVA")
- Output one vatBreakdown entry per printed row, and only printed rows.
- Read each row left to right: "base" comes from the Base column, "rate" from the Taux column, "amount" from the Montant column. Do not move a value to another column or row.
- The base of a row is larger than its amount.

TOTALS
- vatTotal is the total VAT of all rows, labelled "TVA" or "Total TVA". It is not the amount of the first row.
- stampDuty is "Timbre" or "Timbre fiscal".
- grossTotal is the final "TTC" or "Net à payer".
- netTotal is the printed "TOTAL HT", copied exactly as written.

WARNINGS
- Only for values that are unreadable, cut off or inconsistent. Never copy legal terms, payment conditions or penalty interest.
- Use null for anything you cannot read clearly. Do not extract invoice line items."#;

pub fn encode_image(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub async fn call_ollama(images: Vec<String>) -> Result<InvoiceExtraction, String> {
    let request = OllamaRequest {
        model: "qwen2.5vl:7b".into(),
        prompt: EXTRACTION_PROMPT.into(),
        images,
        stream: false,
        format: serde_json::json!("json"),
    };
    let response = reqwest::Client::new()
        .post("http://127.0.0.1:11434/api/generate")
        .json(&request)
        .send()
        .await
        .map_err(|error| format!("Unable to reach Ollama: {error}"))?;

    if !response.status().is_success() {
        return Err(format!("Ollama returned {}", response.status()));
    }

    let ollama: OllamaResponse = response
        .json()
        .await
        .map_err(|error| format!("Invalid Ollama response: {error}"))?;
    let json = extract_json_object(&ollama.response)
        .ok_or_else(|| "Ollama response did not contain a JSON object".to_string())?;
    let mut extraction: InvoiceExtraction =
        serde_json::from_str(json).map_err(|error| format!("Invalid extraction JSON: {error}"))?;

    if extraction.source.pages.is_empty() {
        extraction.source.pages.push(PageEvidence {
            page: 1,
            note: "Model did not provide page evidence".into(),
        });
    }
    Ok(extraction)
}

fn extract_json_object(response: &str) -> Option<&str> {
    let start = response.find('{')?;
    let mut depth = 0;
    for (index, character) in response[start..].char_indices() {
        match character {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&response[start..start + index + 1]);
                }
            }
            _ => {}
        }
    }
    None
}