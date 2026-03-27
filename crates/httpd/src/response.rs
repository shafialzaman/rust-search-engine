use bytes::{BufMut, BytesMut};

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub status_text: &'static str,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    pub keep_alive: bool,
    pub debug_route: &'static str,
}

impl Response {
    pub fn text(
        status: u16,
        status_text: &'static str,
        body: &str,
        keep_alive: bool,
        debug_route: &'static str,
    ) -> Self {
        Self {
            status,
            status_text,
            content_type: "text/plain; charset=utf-8",
            body: body.as_bytes().to_vec(),
            keep_alive,
            debug_route,
        }
    }

    pub fn json(
        status: u16,
        status_text: &'static str,
        body: Vec<u8>,
        keep_alive: bool,
        debug_route: &'static str,
    ) -> Self {
        Self {
            status,
            status_text,
            content_type: "application/json",
            body,
            keep_alive,
            debug_route,
        }
    }
}

pub fn write_response(resp: &Response, out: &mut BytesMut) {
    out.put_slice(b"HTTP/1.1 ");
    out.put_slice(resp.status.to_string().as_bytes());
    out.put_slice(b" ");
    out.put_slice(resp.status_text.as_bytes());
    out.put_slice(b"\r\n");

    out.put_slice(b"Server: httpd/0.1\r\n");
    out.put_slice(b"Content-Type: ");
    out.put_slice(resp.content_type.as_bytes());
    out.put_slice(b"\r\n");
    out.put_slice(b"Content-Length: ");
    out.put_slice(resp.body.len().to_string().as_bytes());
    out.put_slice(b"\r\n");
    out.put_slice(b"Connection: ");
    out.put_slice(if resp.keep_alive { b"keep-alive" } else { b"close" });
    out.put_slice(b"\r\n\r\n");
    out.put_slice(&resp.body);
}

pub fn json_escape_into(s: &str, out: &mut Vec<u8>) {
    for b in s.bytes() {
        match b {
            b'\\' => out.extend_from_slice(br#"\\"#),
            b'"' => out.extend_from_slice(br#"\""#),
            b'\n' => out.extend_from_slice(br#"\n"#),
            b'\r' => out.extend_from_slice(br#"\r"#),
            b'\t' => out.extend_from_slice(br#"\t"#),
            0x00..=0x1F => {
                out.extend_from_slice(format!("\\u{:04x}", b).as_bytes());
            }
            _ => out.push(b),
        }
    }
}
