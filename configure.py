#!/usr/bin/env python3
"""Load config/cabinet.json and config/dossiers/*.json into the app (safe to re-run)."""
import json, pathlib
from api import call

root = pathlib.Path(__file__).parent / "config"
load = lambda p: json.loads(p.read_text(encoding="utf-8"))
failed = False

def show(label, status, data):
    global failed
    ok = status in (200, 201)
    failed |= not ok
    print(f"{label}: {'OK' if ok else f'ERROR {status} {data}'}")

show("cabinet", *call("PUT", "/api/cabinet", load(root / "cabinet.json")))
for path in sorted((root / "dossiers").glob("*.json")):
    d = load(path)
    status, data = call("POST", "/api/dossiers", d)
    if status == 409:  # already exists: update
        status, data = call("PUT", f"/api/dossiers/{d['dossier_id']}", d)
    show(f"dossier {d['dossier_id']}", status, data)

print(json.dumps(call("GET", "/api/config/status")[1], indent=2, ensure_ascii=False))
raise SystemExit(1 if failed else 0)
