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

const EXTRACTION_PROMPT: &str = r#"Extract this Tunisian invoice or supplier credit note.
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
  "vatBreakdown": [{"rate": null, "base": null, "amount": null}],
  "source": {"pages": [{"page": 1, "note": "..." }]},
  "warnings": []
}
Do not extract invoice line items. Use null for uncertain values. Preserve displayed numeric strings exactly (including decimal separators).
Do not invent missing values. Keep stamp duty/retention/withholding raw and in warnings if uncertain."#;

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
