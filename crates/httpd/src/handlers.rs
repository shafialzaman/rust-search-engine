use crate::response::{Response, json_escape_into};
use crate::AppState;

pub fn handler_health(keep_alive: bool) -> Response {
    Response::text(200, "OK", "ok\n", keep_alive, "/health")
}

pub fn handler_ingest(body: &[u8], keep_alive: bool, state: &AppState) -> Response {
    let text = String::from_utf8_lossy(body);
    let doc_id = state.index.ingest(&text);
    Response::json(
        200,
        "OK",
        format!(r#"{{"doc_id":{}}}"#, doc_id.0).into_bytes(),
        keep_alive,
        "/ingest",
    )
}

pub fn handler_search(query: &str, keep_alive: bool, state: &AppState) -> Response {
    let q = query_param(query, "q").unwrap_or("");
    let top_k = query_param(query, "k")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(10)
        .clamp(1, 100);
    let mode = query_param(query, "mode").unwrap_or("bm25");

    // mode=wand uses WAND top-k pruning (faster on large indexes);
    // default is exhaustive BM25 (always correct, simpler).
    let hits = if mode == "wand" {
        state.index.search_wand(q, top_k)
    } else {
        state.index.search(q, top_k)
    };

    let mut out = Vec::with_capacity(256);
    out.extend_from_slice(br#"{"hits":["#);
    for (i, h) in hits.iter().enumerate() {
        if i != 0 {
            out.push(b',');
        }
        out.extend_from_slice(br#"{"doc_id":"#);
        out.extend_from_slice(h.doc_id.0.to_string().as_bytes());
        out.extend_from_slice(br#","score":"#);
        out.extend_from_slice(format!("{:.6}", h.score).as_bytes());
        out.extend_from_slice(br#","snippet":""#);
        json_escape_into(&h.snippet, &mut out);
        out.extend_from_slice(br#""}"#);
    }
    out.extend_from_slice(br#"]}"#);

    Response::json(200, "OK", out, keep_alive, "/search")
}

pub fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    for part in query.split('&') {
        let mut it = part.splitn(2, '=');
        let k = it.next().unwrap_or("");
        if k == key {
            return Some(it.next().unwrap_or(""));
        }
    }
    None
}
