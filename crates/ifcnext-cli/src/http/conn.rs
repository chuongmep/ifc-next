//! The connections under `ifcnext serve`: hyper's HTTP/1.1, bounded for
//! clients that may be hostile, since all of this runs before the token is
//! checked (`axum::serve` has no way to set these bounds).
//!
//! - **Connections.** At most `max` at a time. Past that a connection gets a
//!   canned `503`, written by a task of its own, so that a slow client never
//!   holds up the accept loop.
//! - **Request heads.** At most [`MAX_HEAD`] bytes and [`MAX_HEADERS`]
//!   headers (`431`), and the whole head must arrive within [`HEAD_TIMEOUT`]
//!   of the previous reply: that also closes idle connections.
//! - **Writes.** A client that takes nothing of a reply for
//!   [`WRITE_TIMEOUT`] is dropped. Reading bodies is bounded where they are
//!   read (see [`super::request`]).
//! - **Closing.** What the client still sends is skipped for a moment
//!   ([`LINGER`]): closing with unread bytes would reset the connection, and
//!   the client could lose the reply.

use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::Request;
use hyper_util::rt::{TokioIo, TokioTimer};
use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{ready, Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::{sleep, Instant, Sleep};

/// Most headers in one request.
const MAX_HEADERS: usize = 100;
/// Most bytes in a request head (request line and headers).
const MAX_HEAD: usize = 64 << 10;
/// The whole head must arrive within this time.
const HEAD_TIMEOUT: Duration = Duration::from_secs(30);
/// One write to a client.
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a closing connection skips what the client still sends.
const LINGER: Duration = Duration::from_secs(2);
/// Most bytes skipped on a closing connection: a refused upload is under way.
const MAX_LINGER: usize = 8 << 20;
/// Refused connections being told so at once (more are dropped unanswered).
const REFUSE_QUEUE: usize = 64;
/// How long a refused connection is given to take its 503.
const REFUSE_TIMEOUT: Duration = Duration::from_millis(250);

/// Accept connections for ever, at most `max` open at once; `answer` is
/// given every request and the address it comes from.
pub(super) async fn serve<F, R>(listener: TcpListener, max: usize, answer: F)
where
    F: Fn(IpAddr, Request<Incoming>) -> R + Clone + Send + 'static,
    R: Future<Output = axum::response::Response> + Send + 'static,
{
    let open = Arc::new(Semaphore::new(max.clamp(1, Semaphore::MAX_PERMITS)));
    let refusing = Arc::new(Semaphore::new(REFUSE_QUEUE));
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            // out of file descriptors and the like: do not spin
            sleep(Duration::from_millis(20)).await;
            continue;
        };
        let Ok(slot) = open.clone().try_acquire_owned() else {
            log::warn!(target: "ifcnext::http", "{max} connections open: a new one is refused (503)");
            if let Ok(turn) = refusing.clone().try_acquire_owned() {
                tokio::spawn(async move {
                    let _turn = turn;
                    let _ = tokio::time::timeout(REFUSE_TIMEOUT, refuse(stream)).await;
                });
            }
            continue;
        };
        let answer = answer.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let _ = stream.set_nodelay(true);
            let service = service_fn(move |req| {
                let reply = answer(peer.ip(), req);
                async move { Ok::<_, Infallible>(reply.await) }
            });
            let served = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HEAD_TIMEOUT)
                .max_headers(MAX_HEADERS)
                .max_buf_size(MAX_HEAD)
                // a client may close its side once it has sent the request
                .half_close(true)
                .serve_connection(TokioIo::new(Socket::new(stream, WRITE_TIMEOUT)), service)
                .await;
            if let Err(e) = served {
                log::debug!(target: "ifcnext::http", "connection of {} ended: {e}", peer.ip());
            }
        });
    }
}

/// The canned reply to a connection over the limit.
async fn refuse(mut s: TcpStream) -> io::Result<()> {
    let body = r#"{"error":{"code":"busy","message":"too many connections open; retry later"}}"#;
    let reply = format!("HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nRetry-After: 1\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    s.write_all(reply.as_bytes()).await?;
    Socket::new(s, REFUSE_TIMEOUT).shutdown().await
}

/// A connection whose writes time out and which closes gently.
struct Socket {
    stream: TcpStream,
    write_timeout: Duration,
    /// When the write that is waiting for the client gives up.
    write_until: Option<Pin<Box<Sleep>>>,
    /// Once this side is shut down: how long it still reads, and the bytes skipped.
    linger: Option<(Pin<Box<Sleep>>, usize)>,
}

impl Socket {
    fn new(stream: TcpStream, write_timeout: Duration) -> Socket {
        Socket { stream, write_timeout, write_until: None, linger: None }
    }
}

impl AsyncRead for Socket {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for Socket {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        if let Poll::Ready(r) = Pin::new(&mut self.stream).poll_write(cx, buf) {
            self.write_until = None;
            return Poll::Ready(r);
        }
        let until = Instant::now() + self.write_timeout;
        let timer = self.write_until.get_or_insert_with(|| Box::pin(tokio::time::sleep_until(until)));
        ready!(timer.as_mut().poll(cx));
        Poll::Ready(Err(io::ErrorKind::TimedOut.into()))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        if this.linger.is_none() {
            ready!(Pin::new(&mut this.stream).poll_shutdown(cx))?;
        }
        let (until, skipped) = this.linger.get_or_insert_with(|| (Box::pin(sleep(LINGER)), 0));
        let mut sink = [0u8; 4 << 10];
        while *skipped < MAX_LINGER && until.as_mut().poll(cx).is_pending() {
            let mut buf = ReadBuf::new(&mut sink);
            match ready!(Pin::new(&mut this.stream).poll_read(cx, &mut buf)) {
                Ok(()) if !buf.filled().is_empty() => *skipped += buf.filled().len(),
                // the client closed its side, or went away
                _ => break,
            }
        }
        Poll::Ready(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    fn run(test: impl Future<Output = ()>) {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(test);
    }

    async fn pair() -> (TcpStream, TcpStream) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TcpStream::connect(l.local_addr().unwrap()).await.unwrap();
        (l.accept().await.unwrap().0, client)
    }

    #[test]
    fn a_client_that_reads_nothing_is_dropped() {
        run(async {
            let (server, _client) = pair().await;
            let mut s = Socket::new(server, Duration::from_millis(100));
            let block = vec![0u8; 1 << 20];
            let e = loop {
                if let Err(e) = s.write_all(&block).await {
                    break e;
                }
            };
            assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        });
    }

    #[test]
    fn closing_waits_for_the_client_but_not_for_ever() {
        run(async {
            // unread bytes do not cost the client its reply
            let (server, mut client) = pair().await;
            client.write_all(&[b'x'; 10_000]).await.unwrap();
            let mut s = Socket::new(server, WRITE_TIMEOUT);
            s.write_all(b"reply").await.unwrap();
            let closing = tokio::spawn(async move { s.shutdown().await });
            let mut got = Vec::new();
            client.read_to_end(&mut got).await.unwrap();
            assert_eq!(got, b"reply");
            drop(client);
            closing.await.unwrap().unwrap();
            // a client that never closes is left after LINGER
            let (server, _client) = pair().await;
            let t = Instant::now();
            Socket::new(server, WRITE_TIMEOUT).shutdown().await.unwrap();
            assert!(t.elapsed() >= LINGER && t.elapsed() < LINGER * 3, "{:?}", t.elapsed());
        });
    }
}
