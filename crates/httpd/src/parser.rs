use bytes::BytesMut;
use memchr::memmem;
use tokio::{io::AsyncReadExt, net::TcpStream};

#[derive(Debug)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub keep_alive: bool,
}

pub async fn read_request(
    stream: &mut TcpStream,
    buf: &mut BytesMut,
) -> std::io::Result<Option<Request>> {
    loop {
        if let Some((head_end, headers_end)) = find_headers_end(buf) {
            let head = &buf[..head_end];
            let mut lines = head.split(|&b| b == b'\n');

            let request_line = match lines.next() {
                Some(l) => trim_cr(l),
                None => return Ok(None),
            };
            if request_line.is_empty() {
                return Ok(None);
            }
            let mut parts = request_line.split(|&b| b == b' ');
            let method = std::str::from_utf8(parts.next().unwrap_or(&[]))
                .unwrap_or("")
                .to_string();
            let target = std::str::from_utf8(parts.next().unwrap_or(&[]))
                .unwrap_or("")
                .to_string();
            let _version = parts.next().unwrap_or(&[]);

            let (path, query) = split_path_query(&target);
            let mut headers: Vec<(String, String)> = Vec::new();
            let mut content_length: usize = 0;
            let mut connection_close = false;

            for l in lines {
                let l = trim_cr(l);
                if l.is_empty() {
                    continue;
                }
                if let Some(colon) = l.iter().position(|&b| b == b':') {
                    let (k, v) = l.split_at(colon);
                    let v = &v[1..]; // skip ':'
                    let k = ascii_lower_trim(k);
                    let v_str = ascii_trim(v);
                    if k == "content-length" {
                        content_length = v_str.parse::<usize>().unwrap_or(0);
                    } else if k == "connection" && v_str.eq_ignore_ascii_case("close") {
                        connection_close = true;
                    }
                    headers.push((k, v_str));
                }
            }

            let total_needed = headers_end + content_length;
            if buf.len() >= total_needed {
                let body = buf[headers_end..headers_end + content_length].to_vec();
                buf.split_to(total_needed);
                return Ok(Some(Request {
                    method,
                    path,
                    query,
                    headers,
                    body,
                    keep_alive: !connection_close,
                }));
            }
        }

        // Need more data.
        buf.reserve(8 * 1024);
        let n = stream.read_buf(buf).await?;
        if n == 0 {
            return Ok(None);
        }
    }
}

fn find_headers_end(buf: &BytesMut) -> Option<(usize, usize)> {
    if let Some(pos) = memmem::find(buf, b"\r\n\r\n") {
        return Some((pos + 2, pos + 4));
    }
    if let Some(pos) = memmem::find(buf, b"\n\n") {
        return Some((pos + 1, pos + 2));
    }
    None
}

fn trim_cr(line: &[u8]) -> &[u8] {
    if line.ends_with(b"\r") { &line[..line.len() - 1] } else { line }
}

fn split_path_query(target: &str) -> (String, String) {
    if let Some(qm) = target.find('?') {
        (target[..qm].to_string(), target[qm + 1..].to_string())
    } else {
        (target.to_string(), String::new())
    }
}

fn ascii_trim(s: &[u8]) -> String {
    String::from_utf8_lossy(trim_ascii_ws(s)).to_string()
}

fn ascii_lower_trim(s: &[u8]) -> String {
    let s = trim_ascii_ws(s);
    let mut out = Vec::with_capacity(s.len());
    for &b in s {
        out.push(b.to_ascii_lowercase());
    }
    String::from_utf8_lossy(&out).to_string()
}

fn trim_ascii_ws(mut s: &[u8]) -> &[u8] {
    while let Some((&b, rest)) = s.split_first() {
        if b == b' ' || b == b'\t' { s = rest; } else { break; }
    }
    while let Some((&b, rest)) = s.split_last() {
        if b == b' ' || b == b'\t' { s = rest; } else { break; }
    }
    s
}
