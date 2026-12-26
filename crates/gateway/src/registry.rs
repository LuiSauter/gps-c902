//! Live sessions keyed by IMEI and the command reply waiters keyed by server flag.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use gt06::Imei;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::event::{DisconnectReason, SessionId};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Request from a [`GatewayHandle`](crate::GatewayHandle) to a session task.
pub(crate) enum SessionCmd {
    /// Encode and write a `0x80` command; report whether the write succeeded.
    Command {
        server_flag: u32,
        text: String,
        written: oneshot::Sender<bool>,
    },
}

/// The part of a session other tasks can reach.
pub(crate) struct SessionEntry {
    pub(crate) id: SessionId,
    pub(crate) remote: SocketAddr,
    pub(crate) kill: CancellationToken,
    close_reason: Mutex<Option<DisconnectReason>>,
    pub(crate) cmd_tx: mpsc::Sender<SessionCmd>,
}

impl SessionEntry {
    pub(crate) fn new(
        id: SessionId,
        remote: SocketAddr,
        kill: CancellationToken,
        cmd_tx: mpsc::Sender<SessionCmd>,
    ) -> Self {
        SessionEntry {
            id,
            remote,
            kill,
            close_reason: Mutex::new(None),
            cmd_tx,
        }
    }

    /// Asks the session to close; the first reason wins.
    pub(crate) fn close(&self, reason: DisconnectReason) {
        lock(&self.close_reason).get_or_insert(reason);
        self.kill.cancel();
    }

    pub(crate) fn take_close_reason(&self) -> Option<DisconnectReason> {
        lock(&self.close_reason).take()
    }
}

struct Waiter {
    imei: Imei,
    reply: oneshot::Sender<String>,
}

pub(crate) struct Registry {
    sessions: Mutex<HashMap<Imei, std::sync::Arc<SessionEntry>>>,
    waiters: Mutex<HashMap<u32, Waiter>>,
    next_flag: AtomicU32,
    next_session: AtomicU64,
}

impl Registry {
    pub(crate) fn new() -> Self {
        // Start flags at a time-derived value so a restart does not reuse recent flags.
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as u32 ^ d.subsec_nanos())
            .unwrap_or(1);
        Registry {
            sessions: Mutex::new(HashMap::new()),
            waiters: Mutex::new(HashMap::new()),
            next_flag: AtomicU32::new(seed),
            next_session: AtomicU64::new(1),
        }
    }

    pub(crate) fn next_session_id(&self) -> SessionId {
        self.next_session.fetch_add(1, Relaxed)
    }

    /// A server flag not used by any pending command (never 0).
    pub(crate) fn next_flag(&self) -> u32 {
        let waiters = lock(&self.waiters);
        loop {
            let f = self.next_flag.fetch_add(1, Relaxed);
            if f != 0 && !waiters.contains_key(&f) {
                return f;
            }
        }
    }

    /// Makes `entry` the live session of `imei`; returns the session it replaced.
    pub(crate) fn register(
        &self,
        imei: Imei,
        entry: std::sync::Arc<SessionEntry>,
    ) -> Option<std::sync::Arc<SessionEntry>> {
        let id = entry.id;
        lock(&self.sessions)
            .insert(imei, entry)
            .filter(|old| old.id != id)
    }

    /// Removes `imei` only if session `id` still owns it.
    pub(crate) fn unregister(&self, imei: &Imei, id: SessionId) {
        let mut sessions = lock(&self.sessions);
        if sessions.get(imei).is_some_and(|e| e.id == id) {
            sessions.remove(imei);
        }
    }

    pub(crate) fn get(&self, imei: &Imei) -> Option<std::sync::Arc<SessionEntry>> {
        lock(&self.sessions).get(imei).cloned()
    }

    pub(crate) fn len(&self) -> usize {
        lock(&self.sessions).len()
    }

    pub(crate) fn add_waiter(&self, flag: u32, imei: Imei) -> oneshot::Receiver<String> {
        let (reply, rx) = oneshot::channel();
        lock(&self.waiters).insert(flag, Waiter { imei, reply });
        rx
    }

    pub(crate) fn remove_waiter(&self, flag: u32) {
        lock(&self.waiters).remove(&flag);
    }

    /// Delivers a `0x15` / `0x21` reply to the command waiting for `flag` from `imei`.
    /// `false` if no such waiter (the reply is still emitted as a packet event).
    pub(crate) fn complete(&self, flag: u32, imei: &Imei, text: &str) -> bool {
        let mut waiters = lock(&self.waiters);
        if !waiters.get(&flag).is_some_and(|w| w.imei == *imei) {
            return false;
        }
        waiters
            .remove(&flag)
            .is_some_and(|w| w.reply.send(text.to_string()).is_ok())
    }
}
