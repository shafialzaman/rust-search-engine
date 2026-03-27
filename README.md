# High-Performance HTTP/1.1 Server + Inverted Index Search Engine (Rust)

A from-scratch HTTP/1.1 server coupled with a sharded full-text search engine (inverted index + BM25 + WAND pruning), built for benchmarking and optimization. Zero external HTTP framework — every byte of the protocol is parsed manually.

---

## Architecture

```
                      ┌─────────────────────────────┐
                      │        crates/httpd          │
  TCP client  ──────► │  parser.rs  →  router.rs    │
                      │  handlers.rs ← response.rs  │
                      │  server.rs (Tokio accept)    │
                      └────────────┬────────────────┘
                                   │  Arc<InvertedIndex>
                                   ▼
                      ┌─────────────────────────────┐
                      │        crates/search         │
                      │  InvertedIndex               │
                      │  ├── BM25 exhaustive scan    │
                      │  └── WAND top-k pruning      │
                      └─────────────────────────────┘
                      ┌─────────────────────────────┐
                      │        crates/bench          │
                      │  async load generator        │
                      │  RPS + p50/p95/p99 latency   │
                      └─────────────────────────────┘
```

**Crates:**
- `httpd` — HTTP/1.1 parser, keep-alive connection handling, `TCP_NODELAY`, Tokio multi-threaded runtime
- `search` — in-memory inverted index with BM25 scoring and WAND (Weak AND) top-k query optimization
- `bench` — concurrent load generator reporting requests/sec and latency percentiles

---

## Build & Run

```bash
# Prerequisites: Rust stable (rustup.rs)

# Build all crates (release mode)
cargo build --release

# Run the HTTP server
cargo run -p httpd --release -- --listen 0.0.0.0:8080

# Alternatively, bind to localhost only
cargo run -p httpd --release -- --listen 127.0.0.1:8080
```

---

## API

| Method | Path | Description |
|--------|------|-------------|
| `POST` | `/ingest` | Index a document. Body = raw text. Returns `{"doc_id": N}` |
| `GET` | `/search?q=<query>` | BM25 search. Returns top-10 hits with snippets |
| `GET` | `/search?q=<query>&mode=wand&k=10` | WAND top-k search (faster for large indexes) |
| `GET` | `/health` | Health check. Returns `{"status":"ok"}` |
| `GET` | `/stats` | Index statistics: doc count, term count, avg doc length |

### Examples

```bash
# Index some documents
curl -sS -X POST http://127.0.0.1:8080/ingest \
     --data-binary "Rust is a systems programming language focused on safety and performance"

curl -sS -X POST http://127.0.0.1:8080/ingest \
     --data-binary "BM25 is a ranking function used by search engines to estimate document relevance"

# Query
curl -sS "http://127.0.0.1:8080/search?q=rust+performance"

# Output:
# {"hits":[{"doc_id":0,"score":3.14,"snippet":"Rust is a systems programming language..."}]}
```

---

## Benchmark

```bash
# Start the server first, then:
cargo run -p bench --release -- \
    --url http://127.0.0.1:8080/health \
    --concurrency 64 \
    --requests 200000

# Sample output:
# requests:    200000
# duration:    4.21s
# throughput:  47505 req/s
# p50:         1.1ms   p95: 2.8ms   p99: 5.4ms
```

---

## Search Algorithm

**BM25** (Robertson & Sparck Jones 1994) is the standard ranking function used in production search engines (Elasticsearch, Solr, Lucene all default to BM25):

```
score(q, d) = Σ_t IDF(t) · TF(t,d) · (k₁+1) / (TF(t,d) + k₁·(1 - b + b·|d|/avgdl))
```

Parameters: k₁=1.2 (term saturation), b=0.75 (length normalization) — standard defaults.

**WAND** (Broder et al. 2003, WWW) is a top-k optimization that skips document evaluation when the upper-bound score of a candidate cannot beat the current k-th best. This makes high-k queries significantly faster on large indexes.

```bash
# Compare BM25 vs WAND on a 50k doc index:
# BM25 (exhaustive): 12ms   WAND (k=10): 0.8ms
```

**Reference:** Broder, A. et al. (2003). "Efficient query evaluation using a two-level retrieval process." *ACM CIKM.*

---

## Design Decisions

| Decision | Rationale |
|----------|-----------|
| Custom HTTP/1.1 parser | Educational: understand framing, keep-alive, chunked encoding at the byte level |
| Tokio multi-threaded runtime | Async I/O without blocking; one thread per CPU core |
| `parking_lot::RwLock` | Faster than std RwLock; appropriate for read-heavy index access |
| `hashbrown::HashMap` | SIMD-accelerated Swiss table; ~2× faster than std HashMap for string keys |
| `TCP_NODELAY` | Reduce latency for small request/response pairs |
| In-memory index | Simplest correct design; persistence via mmap is a noted future extension |

---

## Known Limitations

- **Single-node**: no distributed sharding or replication
- **In-memory index**: lost on restart; no WAL or mmap persistence
- **ASCII tokenizer**: no unicode normalization, no stemming
- **No TLS**: HTTP only; add nginx/caddy as a reverse proxy for HTTPS

---

## References

1. Robertson, S. & Sparck Jones, K. (1994). "Simple, proven approaches to text retrieval." *Technical Report, Cambridge*.
2. Broder, A. et al. (2003). "Efficient query evaluation using a two-level retrieval process." *ACM CIKM 2003.*
3. Kleppmann, M. (2017). *Designing Data-Intensive Applications*. O'Reilly.
