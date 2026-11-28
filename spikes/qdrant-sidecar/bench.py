"""Spike M1.0(d) benchmark: upsert N random unit vectors with realistic payloads, then measure
filtered query latency and RSS. Stdlib only. Args: http_port api_key n dims pid"""
import json, math, random, statistics, sys, time, urllib.request

port, key, n, dims, pid = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]), sys.argv[5]
BASE = f"http://127.0.0.1:{port}"
COL = f"chunks__spike__{dims}"
rng = random.Random(42)


def req(method, path, body=None):
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(BASE + path, data=data, method=method,
                               headers={"api-key": key, "content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=120) as resp:
        return json.loads(resp.read() or b"{}")


def rss_mb():
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            if line.startswith("VmRSS"):
                return int(line.split()[1]) // 1024


def vec():
    v = [rng.gauss(0, 1) for _ in range(dims)]
    norm = math.sqrt(sum(x * x for x in v))
    return [x / norm for x in v]


req("PUT", f"/collections/{COL}", {"vectors": {"size": dims, "distance": "Cosine"}})
for field, schema in [("vault_id", {"type": "keyword", "is_tenant": True}), ("note_type", "keyword"),
                      ("project_ids", "keyword"), ("folder_ancestors", "keyword")]:
    req("PUT", f"/collections/{COL}/index", {"field_name": field, "field_schema": schema})

types = ["note", "daily", "decision", "project", "resource"]
projects = [f"p{i}" for i in range(30)]
t0, batch = time.time(), 500
for start in range(0, n, batch):
    pts = [{"id": i, "vector": vec(), "payload": {
        "vault_id": "v1", "doc_id": f"d{i // 6}", "note_type": rng.choice(types),
        "project_ids": rng.sample(projects, rng.randint(0, 2)),
        "folder_ancestors": ["Projects", f"Projects/{rng.choice(projects)}"],
        "line_start": 1, "line_end": 20}} for i in range(start, min(start + batch, n))]
    req("PUT", f"/collections/{COL}/points?wait=true", {"points": pts})
upsert_s = time.time() - t0

# wait for the optimizer to build HNSW
t1 = time.time()
while req("GET", f"/collections/{COL}")["result"]["status"] != "green" and time.time() - t1 < 600:
    time.sleep(0.5)
index_s = time.time() - t1


def bench(label, flt):
    lat = []
    for _ in range(200):
        body = {"query": vec(), "limit": 50, "filter": flt, "with_payload": False}
        s = time.perf_counter(); req("POST", f"/collections/{COL}/points/query", body)
        lat.append((time.perf_counter() - s) * 1000)
    lat.sort()
    print(f"query_{label}_ms p50={statistics.median(lat):.1f} p95={lat[int(len(lat) * .95)]:.1f}")


print(f"points={n} dims={dims} upsert_s={upsert_s:.1f} hnsw_build_s={index_s:.1f} rss_after_load_mb={rss_mb()}")
bench("vault", {"must": [{"key": "vault_id", "match": {"value": "v1"}}]})
bench("project", {"must": [{"key": "vault_id", "match": {"value": "v1"}},
                           {"key": "project_ids", "match": {"value": "p3"}}]})
bench("type+folder", {"must": [{"key": "vault_id", "match": {"value": "v1"}},
                               {"key": "note_type", "match": {"value": "decision"}},
                               {"key": "folder_ancestors", "match": {"value": "Projects/p7"}}]})
print(f"rss_after_queries_mb={rss_mb()}")
