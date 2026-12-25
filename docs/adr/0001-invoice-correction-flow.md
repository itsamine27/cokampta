# ADR 0001: Invoice correction flow reuses the existing PNM export check

## Context

The current flow extracts an invoice with AI, shows the raw JSON, and sends it to `/api/pnm/export`, which runs the existing five export gates. There is no way to correct fields when the arithmetic or field structure is wrong, and a blocked export discards the user's work.

## Decision

1. Add a correction view reachable from a **Correct** button on the main page. It shows the source image on the left and all `InvoiceExtraction` fields on the right, editable, with wrong fields highlighted.
2. Instant client-side checks cover structural validation and reconciliation. They never modify values; they only flag them.
3. On submit, the corrected extraction is sent to the existing `/api/pnm/export` endpoint. The existing `export_pnm` gates remain the authoritative server check; no new server-side validation logic is introduced. A pass re-runs/export completes; a block maps messages to fields where possible and otherwise shows a generic red error, staying in the correction loop.
4. A new VAT rate is added as a new breakdown row. The app rejects the addition if the selected dossier config has no account for that rate and direction, returning the user to the edit page with a red error.
5. The source image is stored server-side and served to the correction page. The main page keeps the extraction and dossier/voucher choices in `sessionStorage` and navigates to `/correct` with the image URL.

## Consequences

- Users can fix missing VAT rates, inconsistent totals, malformed dates/amounts, and incomplete rows without re-uploading or re-entering invoice data.
- The server remains the single authority for exportability, but its messages are not always per-field; field highlighting is best-effort from client checks plus message mapping.
- Strict reconciliation will reject invoices whose net includes stamp duty, fees, discounts, or breakdown rows that intentionally do not sum to net. Those cases need a documented relaxation rather than silent auto-correction.
- `sessionStorage` is prototype-grade: state lives in the tab and is lost on close. A server-side session would be needed for cross-tab/persistence.
- The image endpoint must use generated IDs and safe paths to avoid traversal/overwrite.
