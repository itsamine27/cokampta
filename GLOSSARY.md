# Glossary

Single context for the coKampta invoice PNM workflow.

- **InvoiceExtraction** — the typed JSON structure (`InvoiceExtraction` in `src/model.rs`) produced by the AI/OCR step and editable by the user. It holds document metadata, totals, a VAT breakdown, source page evidence and warnings.
- **VAT breakdown** — the list of VAT rows, each with a `rate`, `base` and `amount`.
- **Reconciliation** — the arithmetic relationship between the totals and the VAT breakdown rows.
- **Structural validation** — checking that fields exist and have the expected shape/type (present, parseable date/amount/numeric rate, complete VAT rows).
- **Correction round** — one pass of the correction flow: user edits fields, the app re-runs checks, and either accepts or returns with errors.
- **PNM export** — the existing `export_pnm` pipeline that renders the 138-character Sage file and writes the `.pnm` and treatment log.
- **Export gate** — one of the five checks inside `export_pnm` (schema/verification, identity, accounting/control, approval, fixed width/encoding).
- **Sandbox only** — the current export status while the verified 138-character Tunisia profile is not confirmed.
- **Source image** — the uploaded invoice/PDF page image shown in the correction pane; stored server-side so it can be reloaded on the correction page.
