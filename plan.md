# Plan: Invoice correction / re-check loop

## Goal

When extraction or math is wrong, let the user correct only the bad fields in a dedicated correction view (image left, fields right, red error banner), add a missing VAT rate, and re-run the existing export check until it passes. Never silently change extracted values.

## Current flow (verified)

- `src/index.html`: file input → `POST /api/extract` → AI JSON shown in `#output`; **Correct** does not exist yet; image is not retained; export sends `dossier_id`, `voucher_kind`, `extraction`, `source_reference` to `/api/pnm/export`.
- `src/ollama.rs`: returns `InvoiceExtraction` (camelCase JSON).
- `src/model.rs:8`: `InvoiceExtraction` and `VatLine` types.
- `src/pnm.rs:195`: `export_pnm` runs gates 1–5 and returns `Blocked`/`SandboxOnly`/`ReadyToImport` with `treatment_log.gate_results`.
- `src/config.rs:276`: `VatAccounts` only defines accounts for 7/13/19 (deductible/collected); `select` resolves rate → account.
- `tests/http_api.rs:232`: persisted export payload and blocked behavior.

## Decisions (from grill)

- Failures that open correction: arithmetic inconsistencies + malformed/missing field structure. PNM gates are not the trigger; they remain the server authority on submit.
- All extraction fields are editable; wrong fields are highlighted, not locked.
- Client gives instant feedback; the existing server export is the authoritative re-check. No new server validation logic.
- A new VAT rate is added only to resolve a missing-rate math problem. If the dossier config has no account for that rate/direction, reject the change and stay on the edit page.
- The source image is stored server-side and shown on the correction page.
- Correction opens as a page from a **Correct** button.
- On a passing server re-check, auto re-run/export and show the result.

## Proposed flow

1. Main page: after extraction (and before/after export), show **Correct** when an extraction exists.
2. Click **Correct** → keep extraction, dossier, voucher, source ref and stored image URL (sessionStorage) → open `/correct`.
3. Correction page: red banner area at top (hidden when clean), image left, all fields right, all editable. Wrong fields highlighted/focused.
4. On edit: run client checks (debounced). Highlight wrong fields, show messages; do not alter values.
5. **Add VAT rate** → append a row (rate, base, amount). Resolve the account through the dossier config for the current direction. If none → reject the addition, stay on the edit page, red error naming the rate; do not mutate the extraction.
6. **Recheck / Submit** → client check, then `POST /api/pnm/export` with the corrected extraction and the same dossier/voucher/source.
   - Success (not blocked) → show export status/artifacts/PNM preview; correction loop ends.
   - Block (422) → map messages to fields where possible (e.g. missing VAT account for a rate → that row; unbalanced/invalid totals → totals), highlight, red banner, stay in the loop.
7. Repeat 4–6 until the server accepts.

## Validation rules

Structural (client):
- Required non-null: document number, document date, net total, gross total, at least one VAT row; each row has non-null rate/base/amount.
- Dates parse in the formats the exporter accepts (`DD/MM/YYYY` or `YYYY-MM-DD`); amounts parse as decimals with spaces/`#,`/`.` separators; rates are non-negative numbers; no empty document number.
- Unknown/extra fields are ignored; no auto-normalization that changes values.

Reconciliation (client), with tolerance of one unit in the last displayed decimal (suggest 0.001; make constant):
1. `netTotal + vatTotal + stampDuty ≈ grossTotal` (stamp treated as 0 when empty; the data model has net as HT excluding stamp and gross as TTC including stamp)
2. `sum(vatBreakdown.base) ≈ netTotal`
3. `vatTotal ≈ sum(vatBreakdown.amount)`
4. each row `amount ≈ base * rate / 100` (rounding per dossier rounding mode; tolerant)

New VAT rate:
- New row is valid only if `vat_accounts.select(direction, rate)` returns an account for the selected dossier.
- Current config supports 7/13/19 only; any other rate requires a dossier config entry. Rejection is explicit and leaves the edit page unchanged.
- Adding a row does not auto-split or adjust existing rows; the user edits the affected existing row's base/amount if needed.

## Server

- Reuse `POST /api/pnm/export` / `export_pnm` unchanged as the authoritative check.
- Add only: an image upload/storage endpoint (multipart → generated ID/path → URL) and serving that URL. No new arithmetic/gate logic.
- Pass corrected extraction plus the existing dossier/voucher/source ref.

## Data flow for the correction page

- Main page keeps `lastExtraction`, dossier/voucher/source ref, and the stored image URL.
- On opening correction, persist these in `sessionStorage` and navigate to `/correct`.
- `/correct` reads them, renders the image and fields, and submits corrections back to `/api/pnm/export`.
- Prototype limitation: tab-local state. Cross-tab/persistence would need a server-side session.

## Tests

- Unit: reconciliation equations (valid; net+vat mismatch; bases mismatch; vatTotal mismatch; row amount mismatch; rounding/tolerance; missing/invalid fields).
- Integration: corrected extraction passes `/api/pnm/export`; uncorrected/blocked extraction still returns 422 and writes a treatment log.
- Manual: missing 7% row added when config has 7 → accepted; same addition when config lacks the rate → rejected with red error and unchanged data; wrong-field highlight and loop.

## Risks / open items

- Strict reconciliation may reject valid invoices with stamp-inclusive net, discounts, or non-summing breakdown rows; needs a documented relaxation or an explicit "ignore equation" path after user confirmation.
- Server gate messages may not map cleanly to fields; unmappable blocks fall back to a generic red banner.
- Image cleanup/orphans and `sessionStorage` limits for large extractions.
- Tolerance and rounding must match the dossier rounding mode to avoid false positives.
