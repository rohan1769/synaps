"""Spike M3 / Picker: can Synapse adopt a Drive folder it did not create, with only `drive.file`?

The desktop Google Picker is the normal OAuth consent URL plus `prompt=consent&trigger_onepick=true`
(https://developers.google.com/workspace/drive/picker/guides/desktop-mobile-picker). The browser
shows a picker; the loopback redirect gets `picked_file_ids` next to the usual `code`. No web page
or API key, but the Cloud project needs the Picker API (picker.googleapis.com) enabled.

Questions (the docs are silent on all but P1's parameters):
  P1  Does the picker flow work with our Desktop client + PKCE + loopback redirect?
  P2  With allow_folder_selection=true, can a folder be picked, and is its ID in picked_file_ids?
  P3  Does picking a folder grant access to its existing direct children (list + download)?
  P4  ... and to files deeper down (a subfolder's children)?
  P5  Can the app write there: update a picked child, create a new file in the picked folder?
  P6  Are files the user adds to the folder AFTER the pick visible?
  P7  Does the grant outlive the session: does a fresh sign-in without the picker ("another
      device") still see the folder and its children?
  Control: a file outside the picked folder stays invisible (we did not get broad access).

Before running (in https://drive.google.com, NOT with Synapse, so the files are not app-created):
  1. Google Cloud console → APIs & Services → enable "Google Picker API" in the Synapse project.
  2. Create a folder  "Synapse picker spike"  in My Drive, upload into it  a.md  and a subfolder
     sub/  containing  b.md  (any small text files).
  3. Upload  outside.md  to My Drive root (the control; do not put it in the folder).

Run:  python3 -I spikes/drive-picker/picker_spike.py   (client file: SYNAPSE_GCP_CLIENT_FILE or
      ~/.config/synapse/google-oauth-client.json). Tokens stay in memory and are never printed.
The spike moves the one file it creates to the Drive trash at the end; your fixtures are left as they are.
"""
import base64, hashlib, http.server, importlib.util, json, os, secrets, sys, threading, time
import urllib.parse, webbrowser

_here = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("drive_spike", os.path.join(_here, "..", "drive-file", "drive_spike.py"))
g6 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(g6)  # reuse post_form / call / multipart / authorize from the G6 spike

SCOPE, API = g6.SCOPE, g6.API
FOLDER = "application/vnd.google-apps.folder"
FIXTURE = "Synapse picker spike"


def authorize_with_picker(client_id, client_secret):
    """The G6 PKCE + loopback flow, plus the picker parameters; also returns picked_file_ids."""
    verifier = secrets.token_urlsafe(64)
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()
    state = secrets.token_urlsafe(16)
    result = {}

    class H(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            q = urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query)
            result["keys"] = sorted(q)  # which parameters came back (values not logged)
            if q.get("state", [None])[0] == state:
                result["code"] = q.get("code", [None])[0]
                result["error"] = q.get("error", [None])[0]
                result["picked"] = [i for i in q.get("picked_file_ids", [""])[0].split(",") if i]
                result["scope"] = q.get("scope", [""])[0]
            self.send_response(200); self.end_headers()
            self.wfile.write(b"Synapse picker spike: you can close this tab.")

        def log_message(self, *a):
            pass

    srv = http.server.HTTPServer(("127.0.0.1", 0), H)
    redirect = f"http://127.0.0.1:{srv.server_port}"
    url = "https://accounts.google.com/o/oauth2/v2/auth?" + urllib.parse.urlencode({
        "client_id": client_id, "redirect_uri": redirect, "response_type": "code", "scope": SCOPE,
        "code_challenge": challenge, "code_challenge_method": "S256", "state": state,
        "access_type": "offline", "prompt": "consent", "trigger_onepick": "true",
        "allow_folder_selection": "true", "allow_multiple": "true"})
    print(f"\n[picker] Opening the browser. Pick the folder  “{FIXTURE}”  (the folder itself, not the files in it).")
    print(f"[picker] If it doesn't open, visit:\n{url}\n")
    webbrowser.open(url)
    t = threading.Thread(target=srv.handle_request); t.start(); t.join(timeout=600)
    srv.server_close()
    if not result.get("code"):
        print(f"[picker] no code; redirect parameters: {result.get('keys')}, error: {result.get('error') or 'timeout'}")
        return None, result
    tok = g6.post_form("https://oauth2.googleapis.com/token", {
        "client_id": client_id, "client_secret": client_secret, "code": result["code"],
        "code_verifier": verifier, "grant_type": "authorization_code", "redirect_uri": redirect})
    print(f"[picker] authorized; redirect parameters: {result['keys']}; picked {len(result['picked'])} item(s)")
    return tok["access_token"], result


def meta(token, fid):
    return g6.call(token, "GET", f"{API}/files/{fid}?fields=id,name,mimeType,parents,trashed")


def children(token, folder_id):
    q = urllib.parse.quote(f"'{folder_id}' in parents and trashed=false")
    st, r = g6.call(token, "GET", f"{API}/files?q={q}&fields=files(id,name,mimeType)&pageSize=100")
    return st, (r.get("files", []) if st == 200 else r)


def find_by_name(token, name):
    q = urllib.parse.quote(f"name='{name}' and trashed=false")
    st, r = g6.call(token, "GET", f"{API}/files?q={q}&fields=files(id,name,mimeType)")
    return r.get("files", []) if st == 200 else []


def survey(token, folder_id, label):
    """What this token can see of the fixture: names of direct children, subfolder children, downloads."""
    out = {"folder_meta": meta(token, folder_id)[0]}
    st, kids = children(token, folder_id)
    out["list_status"] = st
    out["children"] = sorted(k["name"] for k in kids) if st == 200 else []
    out["downloads"], out["grandchildren"] = {}, []
    for k in kids if st == 200 else []:
        if k["mimeType"] == FOLDER:
            st2, gk = children(token, k["id"])
            out["grandchildren"] += [f"{k['name']}/{x['name']}" for x in gk] if st2 == 200 else []
            for x in gk if st2 == 200 else []:
                if x["mimeType"] != FOLDER:
                    out["downloads"][f"{k['name']}/{x['name']}"] = g6.call(token, "GET", f"{API}/files/{x['id']}?alt=media")[0]
        else:
            out["downloads"][k["name"]] = g6.call(token, "GET", f"{API}/files/{k['id']}?alt=media")[0]
    print(f"[{label}] folder meta {out['folder_meta']}, list {st}: {out['children']}; "
          f"deeper: {out['grandchildren']}; downloads: {out['downloads']}")
    return out, kids if st == 200 else []


def main():
    cid, csec = g6.load_client()
    if not cid:
        default = os.path.expanduser("~/.config/synapse/google-oauth-client.json")
        if os.path.exists(default):
            os.environ["SYNAPSE_GCP_CLIENT_FILE"] = default
            cid, csec = g6.load_client()
    if not cid or not csec:
        sys.exit("Set SYNAPSE_GCP_CLIENT_FILE, or put the client at ~/.config/synapse/google-oauth-client.json.")
    R = {}

    # P1, P2: the picker flow itself
    tok, res = authorize_with_picker(cid, csec)
    R["P1_picker_flow_with_pkce"] = tok is not None
    if tok is None:
        R["redirect_parameters"] = res.get("keys")
        return report(R)
    R["granted_scope_is_drive_file_only"] = res.get("scope") == SCOPE
    picked = [(fid, meta(tok, fid)[1]) for fid in res["picked"]]
    R["picked"] = [(m.get("name"), m.get("mimeType")) for _, m in picked]
    folder = next((fid for fid, m in picked if m.get("mimeType") == FOLDER), None)
    R["P2_folder_in_picked_ids"] = folder is not None
    if folder is None:
        print("[picker] no folder among the picked items; P3–P7 need a picked folder.")
        return report(R)

    # P3, P4: existing children and deeper files
    s, kids = survey(tok, folder, "picked session")
    R["P3_direct_children_listed"] = s["children"]
    R["P3_direct_downloads"] = {k: v for k, v in s["downloads"].items() if "/" not in k}
    R["P4_deeper_listed"] = s["grandchildren"]
    R["P4_deeper_downloads"] = {k: v for k, v in s["downloads"].items() if "/" in k}
    R["control_outside_visible"] = bool(find_by_name(tok, "outside.md"))

    # P5: writes into the adopted folder
    a = next((k for k in kids if k["name"] == "a.md"), None)
    if a:
        st, _ = g6.multipart(tok, {}, b"# a\n\nupdated by the Synapse picker spike\n", file_id=a["id"], method="PATCH")
        R["P5_update_existing_child"] = st
    st, created = g6.multipart(tok, {"name": "created-by-spike.md", "parents": [folder]}, b"# created by the spike\n")
    R["P5_create_in_folder"] = st

    # P6: files added after the pick
    input(f"\n[P6] In drive.google.com, upload a new file  c.md  into “{FIXTURE}”, then press Enter here… ")
    _, kids_after = children(tok, folder)
    R["P6_added_later_visible"] = "c.md" in [k["name"] for k in kids_after]

    # P7: a fresh session without the picker ("another device")
    print("\n[P7] Now a normal sign-in without the picker (another device). Use the same Google account.")
    b = g6.authorize(cid, csec, "device B")
    s2, _ = survey(b, folder, "device B")
    R["P7_other_session_sees_folder"] = s2["folder_meta"] == 200
    R["P7_other_session_children"] = s2["children"]
    R["P7_other_session_deeper"] = s2["grandchildren"]

    if st == 200:
        g6.call(tok, "PATCH", f"{API}/files/{created['id']}", {"trashed": True})
    report(R)


def report(R):
    print("\n=== RESULTS ===")
    print(json.dumps(R, indent=2))


if __name__ == "__main__":
    main()
