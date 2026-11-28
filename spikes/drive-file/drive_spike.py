"""Spike M1.0(c): Google Drive `drive.file` behaviour that ADR-003 depends on.

Answers (see docs/research/google-drive-sync-research.md §8):
  1. [BLOCKER] Is a file created by OAuth session A visible to an independent session B
     (same client = "another device"), and to a different client ID in the same Cloud project?
  2. Is sha256Checksum/md5Checksum populated immediately after upload?
  3. Does Drive v3 honour If-Match (412 on stale etag/rev)?
  4. Do pre-generated IDs (files.generateIds) work for idempotent creates (second create → 409)?

Stdlib only. Tokens are kept in memory and never printed or written to disk.
Env: SYNAPSE_GCP_CLIENT_ID, SYNAPSE_GCP_CLIENT_SECRET   (Desktop-app OAuth client)
     optional SYNAPSE_GCP_CLIENT_ID_2, SYNAPSE_GCP_CLIENT_SECRET_2  (second Desktop client, same project)
Run:  python3 -I spikes/drive-file/drive_spike.py
"""
import base64, hashlib, http.server, json, os, secrets, sys, threading, time
import urllib.error, urllib.parse, urllib.request, webbrowser

SCOPE = "https://www.googleapis.com/auth/drive.file"
API = "https://www.googleapis.com/drive/v3"
UPLOAD = "https://www.googleapis.com/upload/drive/v3"


def authorize(client_id, client_secret, label):
    """Installed-app flow: PKCE (S256) + loopback redirect on a random port."""
    verifier = secrets.token_urlsafe(64)
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()
    state = secrets.token_urlsafe(16)
    result = {}

    class H(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            q = urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query)
            if q.get("state", [None])[0] == state:
                result["code"] = q.get("code", [None])[0]
                result["error"] = q.get("error", [None])[0]
            self.send_response(200); self.end_headers()
            self.wfile.write(b"Synapse spike: you can close this tab.")

        def log_message(self, *a):
            pass

    srv = http.server.HTTPServer(("127.0.0.1", 0), H)
    redirect = f"http://127.0.0.1:{srv.server_port}"
    url = "https://accounts.google.com/o/oauth2/v2/auth?" + urllib.parse.urlencode({
        "client_id": client_id, "redirect_uri": redirect, "response_type": "code", "scope": SCOPE,
        "code_challenge": challenge, "code_challenge_method": "S256", "state": state,
        "access_type": "offline", "prompt": "consent select_account"})
    print(f"\n[{label}] Opening browser for consent (use the SAME Google account each time)...")
    print(f"[{label}] If it doesn't open, visit:\n{url}\n")
    webbrowser.open(url)
    t = threading.Thread(target=srv.handle_request); t.start(); t.join(timeout=300)
    srv.server_close()
    if not result.get("code"):
        sys.exit(f"[{label}] authorization failed: {result.get('error') or 'timeout'}")
    tok = post_form("https://oauth2.googleapis.com/token", {
        "client_id": client_id, "client_secret": client_secret, "code": result["code"],
        "code_verifier": verifier, "grant_type": "authorization_code", "redirect_uri": redirect})
    print(f"[{label}] authorized (refresh token issued: {'refresh_token' in tok})")
    return tok["access_token"]


def post_form(url, fields):
    r = urllib.request.Request(url, data=urllib.parse.urlencode(fields).encode(), method="POST")
    with urllib.request.urlopen(r) as resp:
        return json.loads(resp.read())


def call(token, method, url, body=None, headers=None, raw=None):
    h = {"Authorization": f"Bearer {token}"}
    h.update(headers or {})
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    if body is not None and raw is None:
        h["Content-Type"] = "application/json"
    r = urllib.request.Request(url, data=data, method=method, headers=h)
    try:
        with urllib.request.urlopen(r) as resp:
            txt = resp.read()
            return resp.status, (json.loads(txt) if txt else {})
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read() or b"{}")


def multipart(token, meta, content, file_id=None, method="POST", extra_headers=None):
    boundary = "synapse" + secrets.token_hex(8)
    body = (f"--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{json.dumps(meta)}\r\n"
            f"--{boundary}\r\nContent-Type: text/markdown\r\n\r\n").encode() + content + f"\r\n--{boundary}--".encode()
    url = f"{UPLOAD}/files" + (f"/{file_id}" if file_id and method == "PATCH" else "")
    url += "?uploadType=multipart&fields=id,name,md5Checksum,sha256Checksum,headRevisionId,version,appProperties"
    h = {"Content-Type": f"multipart/related; boundary={boundary}"}
    h.update(extra_headers or {})
    return call(token, method, url, raw=body, headers=h)


def main():
    cid, csec = os.environ.get("SYNAPSE_GCP_CLIENT_ID"), os.environ.get("SYNAPSE_GCP_CLIENT_SECRET")
    if not cid or not csec:
        sys.exit("Set SYNAPSE_GCP_CLIENT_ID and SYNAPSE_GCP_CLIENT_SECRET (Desktop-app OAuth client).")
    results = {}

    # --- Device A ---
    a = authorize(cid, csec, "device A")
    st, ids = call(a, "GET", f"{API}/files/generateIds?count=2&space=drive&type=files")
    folder_id, file_id = ids["ids"]
    tag = f"synapse-spike-{int(time.time())}"
    st, folder = call(a, "POST", f"{API}/files?fields=id,name", {
        "id": folder_id, "name": tag, "mimeType": "application/vnd.google-apps.folder"})
    assert st == 200, (st, folder)
    content = f"# Spike\n\ncreated by device A at {time.ctime()}\n".encode()
    st, f = multipart(a, {"id": file_id, "name": "note.md", "parents": [folder_id],
                          "appProperties": {"synapseNodeId": "spike-node-1"}}, content)
    assert st == 200, (st, f)
    results["sha256_immediately"] = bool(f.get("sha256Checksum"))
    results["md5_immediately"] = bool(f.get("md5Checksum"))
    results["md5_matches_local"] = f.get("md5Checksum") == hashlib.md5(content).hexdigest()
    st2, _ = multipart(a, {"id": file_id, "name": "dup.md", "parents": [folder_id]}, b"dup")
    results["generateIds_second_create_status"] = st2   # expect 409 (idempotency)

    # If-Match: send a deliberately stale precondition on an update
    st3, _ = multipart(a, {}, b"# Spike\n\nupdated with stale If-Match\n", file_id=file_id, method="PATCH",
                       extra_headers={"If-Match": '"stale-etag-value"'})
    results["if_match_stale_status"] = st3               # 412 = honoured; 200 = ignored
    st, fa = call(a, "GET", f"{API}/files/{file_id}?fields=headRevisionId,md5Checksum")
    results["update_applied_despite_stale_if_match"] = fa.get("md5Checksum") != f.get("md5Checksum")

    # --- Device B: independent consent session with the same client ---
    b = authorize(cid, csec, "device B (same client)")
    st, fb = call(b, "GET", f"{API}/files/{file_id}?fields=id,name,appProperties")
    results["deviceB_same_client_get_status"] = st
    q = urllib.parse.quote(f"'{folder_id}' in parents and trashed=false")
    st, lb = call(b, "GET", f"{API}/files?q={q}&fields=files(id,name)")
    results["deviceB_same_client_list_count"] = len(lb.get("files", [])) if st == 200 else f"HTTP {st}"
    st, tokb = call(b, "GET", f"{API}/changes/startPageToken")
    results["deviceB_changes_startPageToken_ok"] = st == 200

    # --- Optional: second client ID in the same Cloud project (e.g. a future mobile client) ---
    cid2, csec2 = os.environ.get("SYNAPSE_GCP_CLIENT_ID_2"), os.environ.get("SYNAPSE_GCP_CLIENT_SECRET_2")
    if cid2 and csec2:
        c = authorize(cid2, csec2, "client 2 (same project)")
        st, _ = call(c, "GET", f"{API}/files/{file_id}?fields=id,name")
        results["client2_same_project_get_status"] = st

    # cleanup: trash (not delete) the spike folder
    call(a, "PATCH", f"{API}/files/{folder_id}", {"trashed": True})
    print("\n=== RESULTS (paste these back to Claude) ===")
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
