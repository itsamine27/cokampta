"""Small HTTP client shared by the scripts (standard library only)."""
import json, urllib.error, urllib.request

BASE = "http://127.0.0.1:3000"

def call(method, path, body=None):
    req = urllib.request.Request(BASE + path, method=method,
        data=None if body is None else json.dumps(body).encode(),
        headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req) as r:
            status, raw = r.status, r.read().decode()
    except urllib.error.HTTPError as e:
        status, raw = e.code, e.read().decode()
    except urllib.error.URLError:
        raise SystemExit("Server not reachable: start it first with `cargo run`.")
    try:
        return status, json.loads(raw)
    except ValueError:
        return status, raw
