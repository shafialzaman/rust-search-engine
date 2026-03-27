use std::net::ToSocketAddrs;

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::Instant,
};

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let mut url = "http://127.0.0.1:8080/health".to_string();
    let mut concurrency: usize = 64;
    let mut requests: usize = 200_000;
    let mut method = "GET".to_string();
    let mut body = String::new();

    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--url" => {
                if let Some(v) = args.next() { url = v; }
            }
            "--concurrency" => {
                if let Some(v) = args.next() { concurrency = v.parse().unwrap_or(concurrency); }
            }
            "--requests" => {
                if let Some(v) = args.next() { requests = v.parse().unwrap_or(requests); }
            }
            "--method" => {
                if let Some(v) = args.next() { method = v; }
            }
            "--body" => {
                if let Some(v) = args.next() { body = v; }
            }
            _ => {}
        }
    }

    let (host, port, path) = parse_http_url(&url);
    let addr = (host.as_str(), port)
        .to_socket_addrs()?
        .next()
        .expect("dns resolve failed");

    let per_worker = (requests + concurrency - 1) / concurrency;
    eprintln!(
        "bench url={} method={} concurrency={} total_requests={} (per_worker≈{})",
        url, method, concurrency, requests, per_worker
    );

    let start = Instant::now();
    let mut tasks = Vec::with_capacity(concurrency);
    for _ in 0..concurrency {
        let host = host.clone();
        let path = path.clone();
        let method = method.clone();
        let body = body.clone();
        tasks.push(tokio::spawn(async move {
            worker(addr, host, path, method, body, per_worker).await
        }));
    }

    let mut ok = 0usize;
    let mut all_samples: Vec<f64> = Vec::new();
    for t in tasks {
        let (k, mut samples) = t.await.expect("worker join failed")?;
        ok += k;
        all_samples.append(&mut samples);
    }

    let elapsed = start.elapsed();
    let rps = ok as f64 / elapsed.as_secs_f64().max(1e-9);
    all_samples.sort_by(|a, b| a.total_cmp(b));

    println!("ok_requests={ok}");
    println!("elapsed_s={:.3}", elapsed.as_secs_f64());
    println!("rps={:.0}", rps);
    println!("p50_ms={:.2}", percentile_ms(&all_samples, 0.50));
    println!("p95_ms={:.2}", percentile_ms(&all_samples, 0.95));
    println!("p99_ms={:.2}", percentile_ms(&all_samples, 0.99));

    Ok(())
}

async fn worker(
    addr: std::net::SocketAddr,
    host: String,
    path: String,
    method: String,
    body: String,
    n: usize,
) -> std::io::Result<(usize, Vec<f64>)> {
    let mut s = TcpStream::connect(addr).await?;

    let req = if body.is_empty() {
        format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: keep-alive\r\n\r\n")
    } else {
        format!(
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: keep-alive\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    };
    let req = req.as_bytes();

    let mut ok = 0usize;
    let mut samples_ms: Vec<f64> = Vec::with_capacity(2048);
    let mut buf = vec![0u8; 16 * 1024];

    for i in 0..n {
        let t0 = Instant::now();
        s.write_all(req).await?;

        let (mut head_len, mut content_len) = (0usize, 0usize);
        let mut filled = 0usize;
        loop {
            let r = s.read(&mut buf[filled..]).await?;
            if r == 0 {
                return Ok((ok, samples_ms));
            }
            filled += r;
            if let Some(pos) = twocrcr(&buf[..filled]) {
                head_len = pos + 4;
                content_len = parse_content_length(&buf[..head_len]).unwrap_or(0);
                break;
            }
            if filled == buf.len() {
                buf.resize(buf.len() * 2, 0);
            }
        }
        while filled < head_len + content_len {
            let r = s.read(&mut buf[filled..]).await?;
            if r == 0 {
                break;
            }
            filled += r;
            if filled == buf.len() {
                buf.resize(buf.len() * 2, 0);
            }
        }

        ok += 1;
        if i % 8 == 0 {
            samples_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            if samples_ms.len() > 4096 {
                samples_ms.remove(0);
            }
        }
    }

    Ok((ok, samples_ms))
}

fn parse_http_url(url: &str) -> (String, u16, String) {
    let url = url.strip_prefix("http://").unwrap_or(url);
    let (hostport, path) = match url.find('/') {
        Some(slash) => (&url[..slash], &url[slash..]),
        None => (url, "/"),
    };
    let (host, port) = match hostport.rfind(':') {
        Some(colon) => (
            hostport[..colon].to_string(),
            hostport[colon + 1..].parse::<u16>().unwrap_or(80),
        ),
        None => (hostport.to_string(), 80),
    };
    (host, port, path.to_string())
}

fn twocrcr(b: &[u8]) -> Option<usize> {
    b.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_content_length(head: &[u8]) -> Option<usize> {
    let s = std::str::from_utf8(head).ok()?;
    for line in s.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                return v.trim().parse().ok();
            }
        }
    }
    None
}

fn percentile_ms(samples: &[f64], p: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let idx = ((samples.len() - 1) as f64 * p.clamp(0.0, 1.0)) as usize;
    samples[idx]
}
