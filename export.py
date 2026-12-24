#!/usr/bin/env python3
"""Export an extraction JSON (hand-corrected if needed) to a PNM file.
Example: python export.py samples/extraction.json --dossier alpha --type FF
"""
import argparse, json, pathlib
from api import call

p = argparse.ArgumentParser()
p.add_argument("extraction")
p.add_argument("--dossier", required=True)
p.add_argument("--type", default="FF", choices=["FF", "AF", "FC", "AC"])
a = p.parse_args()

src = pathlib.Path(a.extraction)
status, data = call("POST", "/api/pnm/export", {
    "dossier_id": a.dossier, "voucher_kind": a.type,
    "extraction": json.loads(src.read_text(encoding="utf-8-sig")),
    "source_reference": src.name})

if not isinstance(data, dict) or "status" not in data:
    raise SystemExit(f"Error {status}: {data}")
print("Status:", data["status"])
for gate in data["treatment_log"]["gate_results"]:
    print(f"  [{gate['outcome']}] {gate['gate']}", "; ".join(gate["messages"]))
for key, value in data["artifacts"].items():
    if key.endswith("path") and value:
        print(key, ":", value)
raise SystemExit(1 if data["status"] == "blocked" else 0)
