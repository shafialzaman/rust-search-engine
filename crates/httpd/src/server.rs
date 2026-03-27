use std::{future::Future, net::SocketAddr, time::Instant};

use bytes::BytesMut;
use tokio::{
    io::AsyncWriteExt,
    net::{TcpListener, TcpStream},
};

use crate::{
    parser::read_request,
    response::write_response,
    router::route,
    AppState,
};

pub async fn serve(
    listener: TcpListener,
    state: AppState,
    shutdown: impl Future<Output = ()>,
) {
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            res = listener.accept() => {
                let (stream, peer) = match res {
                    Ok(v) => v,
                    Err(e) => { eprintln!("accept error: {e}"); continue; }
                };
                {
                    let mut s = state.stats.write();
                    s.connections += 1;
                }
                let st = state.clone();
                tokio::spawn(async move {
                    if let Err(e) = handle_conn(stream, peer, st).await {
                        eprintln!("conn {peer} error: {e}");
                    }
                });
            }
            _ = &mut shutdown => {
                eprintln!("shutting down");
                break;
            }
        }
    }
}

pub async fn handle_conn(
    mut stream: TcpStream,
    peer: SocketAddr,
    state: AppState,
) -> std::io::Result<()> {
    let mut read_buf = BytesMut::with_capacity(16 * 1024);
    let mut write_buf = BytesMut::with_capacity(16 * 1024);

    loop {
        let req = match read_request(&mut stream, &mut read_buf).await? {
            Some(r) => r,
            None => return Ok(()),
        };

        {
            let mut s = state.stats.write();
            s.requests += 1;
        }

        let keep_alive = req.keep_alive;
        let start = Instant::now();
        let resp = route(req, &state);
        let elapsed = start.elapsed();

        write_response(&resp, &mut write_buf);
        stream.write_all(&write_buf).await?;
        write_buf.clear();

        eprintln!(
            "{} {} -> {} in {:?} (keep_alive={})",
            peer, resp.debug_route, resp.status, elapsed, keep_alive
        );

        if !keep_alive {
            return Ok(());
        }
    }
}
