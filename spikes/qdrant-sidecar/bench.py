"""Spike M1.0(d) benchmark. Stdlib only.

Args: http_port api_key n dims pid profile mode
  mode=load    create the collection, upload N points, measure memory/latency/recall
  mode=steady  (after a Qdrant restart on the same storage) measure memory/latency/recall only

Data: real embeddings are clustered by topic, so points are drawn around 300 topic centres
(intra-topic cosine ~0.75) and queries come from the same topics. Uniform random vectors are
NOT used: in high dimensions they are nearly equidistant, which makes recall meaningless.

Profiles:
  default  Qdrant defaults (vectors + HNSW + payload in RAM)
  lowmem   vectors on disk + int8 quantization in RAM with rescoring, HNSW/payload on disk
  tuned    default collection; server capped at 2 HTTP workers + 2 search threads (run.sh);
           upload paced like the real pipeline: batches of 64 at <= 1000 points/s
"""
import json, math, random, statistics, sys, threading, time, urllib.request

port, key, n, dims, pid, profile, mode = (sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]),
                                          sys.argv[5], sys.argv[6], sys.argv[7])
BASE = f"http://127.0.0.1:{port}"
COL = f"chunks__spike__{dims}"
TOPICS, NOISE = 300, 0.05


def req(method, path, body=None):
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(BASE + path, data=data, method=method,
                               headers={"api-key": key, "content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=300) as resp:
        return json.loads(resp.read() or b"{}")


def mem():
    out = {}
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            k = line.split(":")[0]
            if k in ("VmRSS", "RssAnon", "RssFile"):
                out[k] = int(line.split()[1]) // 1024
    return f"rss={out.get('VmRSS')}MB anon={out.get('RssAnon')}MB file={out.get('RssFile')}MB"


def anon_mb():
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            if line.startswith("RssAnon"):
                return int(line.split()[1]) // 1024
    return 0


class PeakSampler(threading.Thread):
    """Samples Qdrant's owned memory every 100 ms to catch the true peak during upload."""

    def __init__(self):
        super().__init__(daemon=True)
        self.peak, self.running = 0, True

    def run(self):
        while self.running:
            self.peak = max(self.peak, anon_mb())
            time.sleep(0.1)


def unit(v):
    norm = math.sqrt(sum(x * x for x in v))
    return [x / norm for x in v]


centres_rng = random.Random(7)  # identical topic centres in load and steady modes
CENTRES = [unit([centres_rng.gauss(0, 1) for _ in range(dims)]) for _ in range(TOPICS)]


def clustered(rng):
    c = CENTRES[rng.randrange(TOPICS)]
    return unit([x + rng.gauss(0, NOISE) for x in c])


def search_params():
    return {"quantization": {"rescore": True, "oversampling": 2.0}} if profile == "lowmem" else {}


def bench(label, flt, rng):
    lat = []
    for _ in range(200):
        body = {"query": clustered(rng), "limit": 50, "filter": flt, "with_payload": False, "params": search_params()}
        s = time.perf_counter(); req("POST", f"/collections/{COL}/points/query", body)
        lat.append((time.perf_counter() - s) * 1000)
    lat.sort()
    print(f"query_{label}_ms p50={statistics.median(lat):.1f} p95={lat[int(len(lat) * .95)]:.1f}")


def recall(rng, ef=None):
    hits = total = 0
    for _ in range(100):
        q = clustered(rng)
        exact = req("POST", f"/collections/{COL}/points/query",
                    {"query": q, "limit": 10, "params": {"exact": True}})["result"]["points"]
        params = search_params()
        if ef:
            params["hnsw_ef"] = ef
        approx = req("POST", f"/collections/{COL}/points/query", {"query": q, "limit": 10, "params": params})["result"]["points"]
        hits += len({p["id"] for p in exact} & {p["id"] for p in approx})
        total += 10
    return hits / total


def measure(tag):
    rng = random.Random(99)
    print(f"[{tag}] mem: {mem()}")
    bench("vault", {"must": [{"key": "vault_id", "match": {"value": "v1"}}]}, rng)
    bench("project", {"must": [{"key": "vault_id", "match": {"value": "v1"}},
                               {"key": "project_ids", "match": {"value": "p3"}}]}, rng)
    bench("type+folder", {"must": [{"key": "vault_id", "match": {"value": "v1"}},
                                   {"key": "note_type", "match": {"value": "decision"}},
                                   {"key": "folder_ancestors", "match": {"value": "Projects/p7"}}]}, rng)
    print(f"[{tag}] recall@10 default_ef={recall(rng):.3f} ef128={recall(rng, 128):.3f}")
    print(f"[{tag}] mem after queries: {mem()}")


if mode == "load":
    if profile == "lowmem":
        collection = {
            "vectors": {"size": dims, "distance": "Cosine", "on_disk": True},
            "quantization_config": {"scalar": {"type": "int8", "quantile": 0.99, "always_ram": True}},
            "hnsw_config": {"on_disk": True},
            "on_disk_payload": True,
        }
    else:
        collection = {"vectors": {"size": dims, "distance": "Cosine"}}
    req("PUT", f"/collections/{COL}", collection)
    for field, schema in [("vault_id", {"type": "keyword", "is_tenant": True}), ("note_type", "keyword"),
                          ("project_ids", "keyword"), ("folder_ancestors", "keyword")]:
        req("PUT", f"/collections/{COL}/index", {"field_name": field, "field_schema": schema})

    rng = random.Random(42)
    types = ["note", "daily", "decision", "project", "resource"]
    projects = [f"p{i}" for i in range(30)]
    paced = profile == "tuned"
    batch, rate = (64, 1000.0) if paced else (500, None)
    sampler = PeakSampler(); sampler.start()
    t0 = time.time()
    for start in range(0, n, batch):
        if rate:  # pace like the real embedding pipeline
            ahead = start / rate - (time.time() - t0)
            if ahead > 0:
                time.sleep(ahead)
        pts = [{"id": i, "vector": clustered(rng), "payload": {
            "vault_id": "v1", "doc_id": f"d{i // 6}", "note_type": rng.choice(types),
            "project_ids": rng.sample(projects, rng.randint(0, 2)),
            "folder_ancestors": ["Projects", f"Projects/{rng.choice(projects)}"],
            "line_start": 1, "line_end": 20}} for i in range(start, min(start + batch, n))]
        req("PUT", f"/collections/{COL}/points?wait=true", {"points": pts})
    upsert_s = time.time() - t0
    t1 = time.time()
    while req("GET", f"/collections/{COL}")["result"]["status"] != "green" and time.time() - t1 < 900:
        time.sleep(0.5)
    sampler.running = False; sampler.join()
    print(f"profile={profile} points={n} dims={dims} batch={batch} paced={paced} upsert_s={upsert_s:.1f} optimize_s={time.time() - t1:.1f}")
    print(f"[upload] peak_anon_mb={sampler.peak}")
    print(f"[after-load] mem: {mem()}")
    time.sleep(20)
    measure("after-load+20s")
else:
    info = req("GET", f"/collections/{COL}")["result"]
    print(f"points={info.get('points_count')} segments={info.get('segments_count')} status={info.get('status')}")
    measure("steady-after-restart")
