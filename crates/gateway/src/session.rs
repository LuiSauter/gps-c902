//! One device connection: read, ACK first, decode, queue events, serve commands.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gt06::{Frame, Imei, Packet, proto, split_frame};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, sleep_until, timeout};
use tokio_util::sync::CancellationToken;
use tracing::{Instrument, Span, debug, field, info, info_span, warn};

use crate::directory::BoxFuture;
use crate::event::{DisconnectReason, GatewayEvent};
use crate::gateway::{IpSlot, Shared};
use crate::metrics::{add, inc};
use crate::registry::{SessionCmd, SessionEntry};
use crate::tee::TeeHandle;

const READ_CHUNK: usize = 4096;
/// Commands queued for one session before `send_command` waits.
const COMMAND_QUEUE: usize = 16;

type Lookup = Option<BoxFuture<'static, bool>>;

/// Task body for one accepted connection.
pub(crate) async fn serve(
    shared: Arc<Shared>,
    events: mpsc::Sender<GatewayEvent>,
    stream: TcpStream,
    remote: SocketAddr,
    slot: IpSlot,
    shutdown: CancellationToken,
) {
    let span = info_span!("device", %remote, imei = field::Empty);
    let (cmd_tx, cmd_rx) = mpsc::channel(COMMAND_QUEUE);
    let entry = Arc::new(SessionEntry::new(
        shared.registry.next_session_id(),
        remote,
        shutdown.child_token(),
        cmd_tx,
    ));
    let tee = shared
        .cfg
        .tee_addr
        .clone()
        .map(|addr| TeeHandle::spawn(addr, shared.clone(), span.clone()));
    let session = Session {
        shared,
        entry,
        events,
        remote,
        buf: Vec::with_capacity(READ_CHUNK),
        pending: VecDeque::new(),
        imei: None,
        login_at: SystemTime::now(),
        connect_index: 0,
        serial: 0,
        tee,
        shutdown,
    };
    session.run(stream, cmd_rx).instrument(span).await;
    drop(slot);
}

struct Session {
    shared: Arc<Shared>,
    entry: Arc<SessionEntry>,
    events: mpsc::Sender<GatewayEvent>,
    remote: SocketAddr,
    /// Received bytes not yet split into frames.
    buf: Vec<u8>,
    /// Events waiting for room in the shared channel.
    pending: VecDeque<GatewayEvent>,
    imei: Option<Imei>,
    login_at: SystemTime,
    /// Where `Connected` goes in `pending` once the directory lookup finishes.
    connect_index: usize,
    serial: u16,
    tee: Option<TeeHandle>,
    shutdown: CancellationToken,
}

/// The ACK a frame needs, if any: login, heartbeat and alarms (`0x16`, `0x26`) echo
/// protocol and serial; `0x94` in an extended frame echoes the subtype too.
fn ack_for(frame: &Frame) -> Option<Vec<u8>> {
    match frame.proto {
        proto::LOGIN | proto::HEARTBEAT | proto::ALARM | proto::ALARM_ALT => {
            Some(gt06::ack(frame.proto, frame.serial))
        }
        proto::INFO_TRANSFER if frame.extended => frame
            .content
            .first()
            .map(|sub| gt06::ack_extended(proto::INFO_TRANSFER, *sub, frame.serial)),
        proto::INFO_TRANSFER => Some(gt06::ack(frame.proto, frame.serial)),
        _ => None,
    }
}

async fn wait_lookup(lookup: &mut Lookup) -> bool {
    match lookup {
        Some(f) => f.as_mut().await,
        None => std::future::pending().await,
    }
}

impl Session {
    async fn run(mut self, mut stream: TcpStream, mut cmd_rx: mpsc::Receiver<SessionCmd>) {
        let metrics = &self.shared.metrics;
        inc(&metrics.connections_open);
        let _ = stream.set_nodelay(true);
        debug!("connection accepted");

        let cfg = &self.shared.cfg;
        let (idle_timeout, max_pending, max_buffer) =
            (cfg.idle_timeout, cfg.max_pending_events, cfg.max_buffer);
        let mut idle_deadline = Instant::now() + idle_timeout;
        let mut rbuf = vec![0u8; READ_CHUNK];
        let mut lookup: Lookup = None;
        let kill = self.entry.kill.clone();
        let events = self.events.clone();

        let reason = loop {
            let can_read = self.pending.len() < max_pending;
            let can_forward = lookup.is_none() && !self.pending.is_empty();
            let room = max_buffer.saturating_sub(self.buf.len()).min(READ_CHUNK);
            if room == 0 {
                break DisconnectReason::BufferOverflow;
            }
            let read_buf = rbuf.get_mut(..room).unwrap_or_default();
            tokio::select! {
                biased;
                () = kill.cancelled() => break self.kill_reason(),
                Some(cmd) = cmd_rx.recv() => {
                    if let Err(r) = self.on_command(&mut stream, cmd).await {
                        break r;
                    }
                }
                known = wait_lookup(&mut lookup), if lookup.is_some() => {
                    lookup = None;
                    self.on_known(known);
                }
                permit = events.reserve(), if can_forward => match permit {
                    Ok(permit) => {
                        if let Some(ev) = self.pending.pop_front() {
                            permit.send(ev);
                        }
                    }
                    Err(_) => {
                        // Consumer gone: keep serving the device, drop the events.
                        add(&self.shared.metrics.events_dropped, self.pending.len());
                        self.pending.clear();
                    }
                },
                r = stream.read(read_buf), if can_read => match r {
                    Ok(0) => break DisconnectReason::PeerClosed,
                    Ok(n) => {
                        idle_deadline = Instant::now() + idle_timeout;
                        let bytes = rbuf.get(..n).unwrap_or_default();
                        if let Err(r) = self.on_bytes(&mut stream, bytes, &mut lookup).await {
                            break r;
                        }
                    }
                    Err(e) => break DisconnectReason::Io(e.to_string()),
                },
                () = sleep_until(idle_deadline), if can_read => break DisconnectReason::IdleTimeout,
            }
        };

        drop(stream);
        self.tee = None;
        if let Some(imei) = self.imei.clone() {
            self.shared.registry.unregister(&imei, self.entry.id);
            if let Some(mut f) = lookup.take() {
                let known = f.as_mut().await;
                self.on_known(known);
            }
            info!(%imei, %reason, "device disconnected");
            self.pending.push_back(GatewayEvent::Disconnected {
                session: self.entry.id,
                imei,
                remote_addr: self.remote,
                at: SystemTime::now(),
                reason,
            });
        } else {
            debug!(%reason, "connection closed before login");
        }
        self.shared
            .metrics
            .connections_open
            .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        self.flush().await;
    }

    fn kill_reason(&self) -> DisconnectReason {
        self.entry
            .take_close_reason()
            .unwrap_or(if self.shutdown.is_cancelled() {
                DisconnectReason::Shutdown
            } else {
                DisconnectReason::Kicked
            })
    }

    fn next_serial(&mut self) -> u16 {
        self.serial = self.serial.checked_add(1).unwrap_or(1);
        self.serial
    }

    async fn write(&self, stream: &mut TcpStream, bytes: &[u8]) -> Result<(), DisconnectReason> {
        match timeout(self.shared.cfg.write_timeout, stream.write_all(bytes)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(DisconnectReason::Io(e.to_string())),
            Err(_) => Err(DisconnectReason::WriteTimeout),
        }
    }

    fn raw_out(&mut self, raw: Vec<u8>) {
        inc(&self.shared.metrics.frames_out);
        self.pending.push_back(GatewayEvent::RawOut {
            imei: self.imei.clone(),
            remote_addr: self.remote,
            at: SystemTime::now(),
            raw,
        });
    }

    /// Splits `bytes` into frames, ACKs the ones that need it (one write per read), then
    /// queues the events. Nothing reaches the consumer before the ACK write finished.
    async fn on_bytes(
        &mut self,
        stream: &mut TcpStream,
        bytes: &[u8],
        lookup: &mut Lookup,
    ) -> Result<(), DisconnectReason> {
        let read_at = Instant::now();
        let received_at = SystemTime::now();
        let metrics = &self.shared.metrics;
        add(&metrics.bytes_in, bytes.len());
        if let Some(tee) = &self.tee {
            tee.data(bytes);
        }
        self.buf.extend_from_slice(bytes);

        let mut acks: Vec<Vec<u8>> = Vec::new();
        loop {
            match split_frame(&self.buf) {
                Ok(None) => break,
                Err(e) => {
                    let skip = e.skip().clamp(1, self.buf.len().max(1));
                    let raw: Vec<u8> = self.buf.drain(..skip.min(self.buf.len())).collect();
                    self.frame_error(raw, e.to_string(), received_at);
                }
                Ok(Some((frame, used))) => {
                    let raw: Vec<u8> = self.buf.drain(..used.min(self.buf.len())).collect();
                    if raw.len() > self.shared.cfg.max_frame_len {
                        let msg = format!(
                            "frame of {} bytes exceeds the {} byte limit",
                            raw.len(),
                            self.shared.cfg.max_frame_len
                        );
                        self.frame_error(raw, msg, received_at);
                        continue;
                    }
                    inc(&self.shared.metrics.packets_in);
                    if let Some(ack) = ack_for(&frame) {
                        acks.push(ack);
                    }
                    let packet = Packet::decode(&frame);
                    match &packet {
                        Ok(Packet::Login { imei, .. }) => self.on_login(imei, &raw, lookup),
                        Ok(
                            Packet::CommandReply {
                                server_flag, text, ..
                            }
                            | Packet::CommandReplyEncoded {
                                server_flag, text, ..
                            },
                        ) => self.on_reply(*server_flag, text),
                        Ok(_) => {}
                        Err(e) => {
                            inc(&self.shared.metrics.decode_errors);
                            warn!(imei = ?self.imei.as_ref().map(Imei::as_str),
                                proto = frame.proto, "undecodable packet: {e}");
                        }
                    }
                    self.pending.push_back(GatewayEvent::Packet {
                        imei: self.imei.clone(),
                        remote_addr: self.remote,
                        received_at,
                        raw,
                        proto: frame.proto,
                        serial: frame.serial,
                        packet: packet.map_err(|e| e.to_string()),
                    });
                }
            }
        }

        if !acks.is_empty() {
            self.write(stream, &acks.concat()).await?;
            let latency = read_at.elapsed();
            for ack in acks {
                self.shared.metrics.ack_latency.record(latency);
                self.raw_out(ack);
            }
            if latency > Duration::from_millis(100) {
                warn!(imei = ?self.imei.as_ref().map(Imei::as_str), ?latency, "slow ACK");
            }
        }
        if self.buf.len() >= self.shared.cfg.max_buffer {
            return Err(DisconnectReason::BufferOverflow);
        }
        Ok(())
    }

    fn frame_error(&mut self, raw: Vec<u8>, error: String, at: SystemTime) {
        inc(&self.shared.metrics.frame_errors);
        debug!(imei = ?self.imei.as_ref().map(Imei::as_str), len = raw.len(), "frame error: {error}");
        self.pending.push_back(GatewayEvent::FrameError {
            imei: self.imei.clone(),
            remote_addr: self.remote,
            at,
            raw,
            error,
        });
    }

    fn on_login(&mut self, imei: &Imei, raw: &[u8], lookup: &mut Lookup) {
        match &self.imei {
            Some(current) if current == imei => {
                debug!(%imei, "repeated login on the same connection");
                return;
            }
            Some(current) => {
                warn!(imei = %current, new_imei = %imei,
                    "login with a different IMEI on the same connection ignored");
                return;
            }
            None => {}
        }
        Span::current().record("imei", field::display(imei));
        self.imei = Some(imei.clone());
        self.login_at = SystemTime::now();
        if let Some(old) = self
            .shared
            .registry
            .register(imei.clone(), self.entry.clone())
        {
            info!(%imei, old_remote = %old.remote, "new login replaces the previous session");
            old.close(DisconnectReason::Replaced);
        }
        if let Some(tee) = &self.tee {
            tee.login(raw.to_vec());
        }
        self.connect_index = self.pending.len();
        let directory = self.shared.directory.clone();
        let limit = self.shared.cfg.directory_timeout;
        let imei = imei.clone();
        *lookup = Some(Box::pin(async move {
            match timeout(limit, directory.is_known_dyn(&imei)).await {
                Ok(known) => known,
                Err(_) => {
                    warn!(%imei, "device directory lookup timed out; reporting the IMEI as unknown");
                    false
                }
            }
        }));
    }

    fn on_known(&mut self, known: bool) {
        let Some(imei) = self.imei.clone() else {
            return;
        };
        if known {
            info!(%imei, "device logged in");
        } else {
            warn!(%imei, "unknown IMEI logged in; flagged known=false for quarantine");
        }
        let at = self.connect_index.min(self.pending.len());
        self.pending.insert(
            at,
            GatewayEvent::Connected {
                session: self.entry.id,
                imei,
                remote_addr: self.remote,
                at: self.login_at,
                known,
            },
        );
    }

    fn on_reply(&self, server_flag: u32, text: &str) {
        let Some(imei) = &self.imei else {
            debug!(server_flag, "command reply before login");
            return;
        };
        if self.shared.registry.complete(server_flag, imei, text) {
            info!(%imei, server_flag, %text, "command reply");
        } else {
            info!(%imei, server_flag, %text, "command reply matches no pending command");
        }
    }

    async fn on_command(
        &mut self,
        stream: &mut TcpStream,
        cmd: SessionCmd,
    ) -> Result<(), DisconnectReason> {
        let SessionCmd::Command {
            server_flag,
            text,
            written,
        } = cmd;
        let serial = self.next_serial();
        let raw = match gt06::command(server_flag, &text, serial) {
            Ok(raw) => raw,
            Err(e) => {
                warn!(imei = ?self.imei.as_ref().map(Imei::as_str), "command not encodable: {e}");
                let _ = written.send(false);
                return Ok(());
            }
        };
        match self.write(stream, &raw).await {
            Ok(()) => {
                info!(imei = ?self.imei.as_ref().map(Imei::as_str), server_flag, %text, "command sent");
                self.raw_out(raw);
                let _ = written.send(true);
                Ok(())
            }
            Err(reason) => {
                let _ = written.send(false);
                Err(reason)
            }
        }
    }

    /// Hands the remaining events to the consumer. Waits as long as needed, except during
    /// shutdown, where it gives up after `shutdown_grace`.
    async fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let shutdown = self.shutdown.clone();
        let grace = self.shared.cfg.shutdown_grace;
        let deadline = async move {
            shutdown.cancelled().await;
            sleep(grace).await;
        };
        tokio::pin!(deadline);
        let events = self.events.clone();
        while let Some(ev) = self.pending.pop_front() {
            tokio::select! {
                r = events.send(ev) => if r.is_err() {
                    add(&self.shared.metrics.events_dropped, self.pending.len() + 1);
                    self.pending.clear();
                },
                () = &mut deadline => {
                    let n = self.pending.len() + 1;
                    add(&self.shared.metrics.events_dropped, n);
                    warn!(imei = ?self.imei.as_ref().map(Imei::as_str), dropped = n,
                        "shutdown: consumer did not take the last events");
                    self.pending.clear();
                }
            }
        }
    }
}
