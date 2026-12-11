//! Tee mode: copy one session's raw inbound bytes to a second backend (`docs/plan.md`
//! §11). The copy is best effort and can never slow down or break the device session.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout};
use tracing::{Instrument, Span, debug, info, warn};

use crate::gateway::Shared;
use crate::metrics::{add, inc};

/// Chunks buffered for a slow tee backend before bytes are dropped.
const TEE_QUEUE: usize = 256;
const BACKOFF_INITIAL: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(60);
const IO_TIMEOUT: Duration = Duration::from_secs(5);

enum TeeMsg {
    /// Raw bytes exactly as read from the device.
    Data(Vec<u8>),
    /// The session's login frame, replayed first on every later tee connection so the
    /// second backend can attribute the stream.
    Login(Vec<u8>),
}

/// Sender side owned by the session. Dropping it ends the tee task and closes the tee
/// connection.
pub(crate) struct TeeHandle {
    tx: mpsc::Sender<TeeMsg>,
    shared: Arc<Shared>,
}

impl TeeHandle {
    pub(crate) fn spawn(addr: String, shared: Arc<Shared>, span: Span) -> Self {
        let (tx, rx) = mpsc::channel(TEE_QUEUE);
        tokio::spawn(run(addr, rx, shared.clone()).instrument(span));
        TeeHandle { tx, shared }
    }

    /// Never waits: when the queue is full the bytes are dropped and counted.
    pub(crate) fn data(&self, bytes: &[u8]) {
        if self.tx.try_send(TeeMsg::Data(bytes.to_vec())).is_err() {
            add(&self.shared.metrics.tee_dropped_bytes, bytes.len());
        }
    }

    pub(crate) fn login(&self, raw: Vec<u8>) {
        let _ = self.tx.try_send(TeeMsg::Login(raw));
    }
}

struct Backoff {
    next_try: Instant,
    delay: Duration,
}

async fn run(addr: String, mut rx: mpsc::Receiver<TeeMsg>, shared: Arc<Shared>) {
    let metrics = &shared.metrics;
    let mut conn: Option<TcpStream> = None;
    let mut login: Option<Vec<u8>> = None;
    let mut backoff = Backoff {
        next_try: Instant::now(),
        delay: BACKOFF_INITIAL,
    };
    let mut discard = vec![0u8; 1024];
    loop {
        let msg = tokio::select! {
            m = rx.recv() => m,
            r = read_some(&mut conn, &mut discard), if conn.is_some() => {
                // Replies from the second backend are read and ignored.
                if !matches!(r, Ok(n) if n > 0) {
                    debug!(%addr, "tee backend closed the connection");
                    conn = None;
                }
                continue;
            }
        };
        let bytes = match msg {
            None => break,
            Some(TeeMsg::Login(raw)) => {
                login = Some(raw);
                continue;
            }
            Some(TeeMsg::Data(bytes)) => bytes,
        };
        if conn.is_none() && Instant::now() >= backoff.next_try {
            conn = connect(&addr, login.as_deref(), &mut backoff, &shared).await;
        }
        let sent = match conn.as_mut() {
            Some(stream) => matches!(
                timeout(IO_TIMEOUT, stream.write_all(&bytes)).await,
                Ok(Ok(()))
            ),
            None => false,
        };
        if sent {
            add(&metrics.tee_bytes, bytes.len());
        } else {
            add(&metrics.tee_dropped_bytes, bytes.len());
            if conn.take().is_some() {
                warn!(%addr, "tee write failed; reconnecting later");
                backoff.next_try = Instant::now() + backoff.delay;
            }
        }
    }
    debug!(%addr, "tee closed");
}

async fn read_some(conn: &mut Option<TcpStream>, buf: &mut [u8]) -> std::io::Result<usize> {
    match conn {
        Some(stream) => stream.read(buf).await,
        None => std::future::pending().await,
    }
}

async fn connect(
    addr: &str,
    login: Option<&[u8]>,
    backoff: &mut Backoff,
    shared: &Shared,
) -> Option<TcpStream> {
    let attempt = async {
        let mut stream = TcpStream::connect(addr).await?;
        stream.set_nodelay(true)?;
        if let Some(login) = login {
            stream.write_all(login).await?;
        }
        std::io::Result::Ok(stream)
    };
    match timeout(IO_TIMEOUT, attempt).await {
        Ok(Ok(stream)) => {
            info!(%addr, replayed_login = login.is_some(), "tee connected");
            backoff.delay = BACKOFF_INITIAL;
            Some(stream)
        }
        failure => {
            let error = match failure {
                Ok(Err(e)) => e.to_string(),
                _ => "timeout".into(),
            };
            inc(&shared.metrics.tee_connect_failures);
            warn!(%addr, retry_in = ?backoff.delay, "tee connect failed: {error}");
            backoff.next_try = Instant::now() + backoff.delay;
            backoff.delay = (backoff.delay * 2).min(BACKOFF_MAX);
            None
        }
    }
}
