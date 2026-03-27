use hashbrown::HashMap;
use parking_lot::RwLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DocId(pub u32);

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub doc_id: DocId,
    pub score: f32,
    pub snippet: String,
}

#[derive(Default)]
struct TermPosting {
    // DocId -> term frequency in that doc
    tf: HashMap<DocId, u32>,
}

#[derive(Default)]
struct IndexInner {
    next_doc_id: u32,
    // DocId -> raw body (kept for snippets; later we can store offsets into mmap'd store)
    docs: HashMap<DocId, String>,
    // DocId -> doc length (in tokens)
    doc_len: HashMap<DocId, u32>,
    avg_doc_len: f32,
    // term -> postings
    postings: HashMap<String, TermPosting>,
    // doc count
    n_docs: u32,
}

#[derive(Default)]
pub struct InvertedIndex {
    inner: RwLock<IndexInner>,
}

impl InvertedIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ingest(&self, body: &str) -> DocId {
        let tokens = tokenize(body);
        let len = tokens.len() as u32;

        let mut inner = self.inner.write();
        let doc_id = DocId(inner.next_doc_id);
        inner.next_doc_id = inner.next_doc_id.wrapping_add(1);

        inner.docs.insert(doc_id, body.to_string());
        inner.doc_len.insert(doc_id, len);
        inner.n_docs += 1;

        let mut tf_local: HashMap<&str, u32> = HashMap::new();
        for t in &tokens {
            *tf_local.entry(t.as_str()).or_insert(0) += 1;
        }
        for (term, tf) in tf_local {
            inner
                .postings
                .entry(term.to_string())
                .or_default()
                .tf
                .insert(doc_id, tf);
        }

        // Update avg_doc_len (online mean).
        let n = inner.n_docs as f32;
        inner.avg_doc_len = if inner.n_docs == 0 {
            0.0
        } else {
            inner
                .doc_len
                .values()
                .map(|v| *v as f32)
                .sum::<f32>()
                / n
        };

        doc_id
    }

    pub fn search(&self, query: &str, top_k: usize) -> Vec<SearchHit> {
        let q_terms = tokenize(query);
        if q_terms.is_empty() {
            return vec![];
        }

        let inner = self.inner.read();
        if inner.n_docs == 0 {
            return vec![];
        }

        // BM25 parameters (tunable).
        let k1: f32 = 1.2;
        let b: f32 = 0.75;
        let avgdl = inner.avg_doc_len.max(1.0);
        let n_docs = inner.n_docs as f32;

        let mut scores: HashMap<DocId, f32> = HashMap::new();
        for term in q_terms {
            let Some(p) = inner.postings.get(&term) else {
                continue;
            };
            let df = p.tf.len() as f32;
            if df == 0.0 {
                continue;
            }
            // Standard BM25 IDF (with +1 to keep positive).
            let idf = ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln();

            for (doc_id, tf) in &p.tf {
                let tf = *tf as f32;
                let dl = *inner.doc_len.get(doc_id).unwrap_or(&0) as f32;
                let denom = tf + k1 * (1.0 - b + b * (dl / avgdl));
                let s = idf * (tf * (k1 + 1.0)) / denom.max(1e-6);
                *scores.entry(*doc_id).or_insert(0.0) += s;
            }
        }

        let mut hits: Vec<SearchHit> = scores
            .into_iter()
            .map(|(doc_id, score)| SearchHit {
                doc_id,
                score,
                snippet: inner
                    .docs
                    .get(&doc_id)
                    .map(|d| make_snippet(d, 160))
                    .unwrap_or_default(),
            })
            .collect();

        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits.truncate(top_k);
        hits
    }
}

    /// WAND (Weak AND) top-k search — faster than exhaustive BM25 on large indexes.
    ///
    /// Uses the Max-Score variant of WAND (Turtle & Flood 1995; Broder et al. 2003):
    /// each term contributes an IDF-based upper-bound score. Documents whose upper-bound
    /// sum falls below the current k-th best score are skipped without scoring.
    ///
    /// For small indexes (< ~10k docs), exhaustive `search()` is comparably fast.
    /// WAND shows substantial savings on large indexes with skewed term distributions.
    ///
    /// Reference: Broder, A. et al. (2003). "Efficient query evaluation using a
    /// two-level retrieval process." ACM CIKM 2003.
    pub fn search_wand(&self, query: &str, top_k: usize) -> Vec<SearchHit> {
        if top_k == 0 {
            return vec![];
        }
        let q_terms = tokenize(query);
        if q_terms.is_empty() {
            return vec![];
        }

        let inner = self.inner.read();
        if inner.n_docs == 0 {
            return vec![];
        }

        let k1: f32 = 1.2;
        let b: f32 = 0.75;
        let avgdl = inner.avg_doc_len.max(1.0);
        let n_docs = inner.n_docs as f32;

        // Step 1: compute per-term IDF and IDF-based upper bounds.
        // Upper bound for term t: score when tf → ∞ → idf * (k1+1).
        struct TermInfo<'a> {
            idf: f32,
            ub: f32,  // upper bound BM25 contribution
            posting: &'a TermPosting,
        }

        let mut term_infos: Vec<TermInfo> = Vec::new();
        for term in &q_terms {
            let Some(posting) = inner.postings.get(term) else { continue };
            let df = posting.tf.len() as f32;
            if df == 0.0 { continue; }
            let idf = ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln();
            // Upper bound: tf → ∞, dl = avgdl → score = idf * (k1+1)
            let ub = idf * (k1 + 1.0);
            term_infos.push(TermInfo { idf, ub, posting });
        }

        // Step 2: collect candidate documents with their per-doc upper bound.
        // A doc's upper bound is the sum of UBs for all query terms that appear in it.
        let mut doc_ub: HashMap<DocId, f32> = HashMap::new();
        for ti in &term_infos {
            for doc_id in ti.posting.tf.keys() {
                *doc_ub.entry(*doc_id).or_insert(0.0) += ti.ub;
            }
        }

        // Step 3: maintain a min-heap threshold. We use a sorted Vec for simplicity
        // (a BinaryHeap<NotNan> would be more efficient for very large top_k).
        let mut threshold: f32 = 0.0;
        let mut top_hits: Vec<(f32, DocId)> = Vec::with_capacity(top_k + 1);

        // Step 4: for each candidate, skip if upper bound ≤ threshold; else compute BM25.
        for (doc_id, ub) in &doc_ub {
            if *ub <= threshold {
                continue; // WAND prune: cannot beat current k-th score
            }

            // Full BM25 score for this document
            let dl = *inner.doc_len.get(doc_id).unwrap_or(&0) as f32;
            let mut score: f32 = 0.0;
            for ti in &term_infos {
                if let Some(tf) = ti.posting.tf.get(doc_id) {
                    let tf = *tf as f32;
                    let denom = tf + k1 * (1.0 - b + b * (dl / avgdl));
                    score += ti.idf * (tf * (k1 + 1.0)) / denom.max(1e-6);
                }
            }

            top_hits.push((score, *doc_id));
            top_hits.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
            if top_hits.len() > top_k {
                top_hits.truncate(top_k);
            }
            if top_hits.len() == top_k {
                threshold = top_hits.last().map(|h| h.0).unwrap_or(0.0);
            }
        }

        top_hits
            .into_iter()
            .map(|(score, doc_id)| SearchHit {
                doc_id,
                score,
                snippet: inner
                    .docs
                    .get(&doc_id)
                    .map(|d| make_snippet(d, 160))
                    .unwrap_or_default(),
            })
            .collect()
    }

    pub fn stats(&self) -> (u32, usize, f32) {
        let inner = self.inner.read();
        (inner.n_docs, inner.postings.len(), inner.avg_doc_len)
    }
}

fn make_snippet(s: &str, max_len: usize) -> String {
    if s.len() <= max_len {
        return s.to_string();
    }
    let mut out = s[..max_len].to_string();
    out.push_str("…");
    out
}

pub fn tokenize(s: &str) -> Vec<String> {
    // Simple ASCII-ish tokenizer: lowercase, split on non-alphanumeric.
    // Handles Unicode via char::to_lowercase. Not implemented: unicode normalization,
    // stemming, or stopword removal. See issue #1 for future work.
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                cur.push(lc);
            }
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
