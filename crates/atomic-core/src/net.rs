//! Per-connection outbound packet queue.
//!
//! Vanilla never drops packets for a connected client: a client that cannot keep up is
//! eventually disconnected instead. `PacketTx::try_send` therefore always enqueues (no silent
//! loss that would desynchronise the client), while queued bytes are accounted so that a client
//! exceeding [`HARD_LIMIT_BYTES`] is flagged for disconnect, bounding memory per connection.
//! Bulk producers (chunk streaming) use [`PacketTx::send`], which waits while the queue is above
//! [`SOFT_LIMIT_BYTES`] so gameplay packets are never starved.

use bytes::Bytes;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;

pub const SOFT_LIMIT_BYTES: usize = 2 * 1024 * 1024;
pub const HARD_LIMIT_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug)]
struct Shared {
    queued: AtomicUsize,
    overflow: AtomicBool,
}

#[derive(Debug, Clone)]
pub struct PacketTx {
    inner: mpsc::UnboundedSender<Bytes>,
    shared: Arc<Shared>,
}

#[derive(Debug)]
pub struct PacketRx {
    inner: mpsc::UnboundedReceiver<Bytes>,
    shared: Arc<Shared>,
}

/// Create a connected queue pair.
pub fn packet_channel() -> (PacketTx, PacketRx) {
    let (tx, rx) = mpsc::unbounded_channel();
    let shared = Arc::new(Shared { queued: AtomicUsize::new(0), overflow: AtomicBool::new(false) });
    (PacketTx { inner: tx, shared: Arc::clone(&shared) }, PacketRx { inner: rx, shared })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Closed;

impl PacketTx {
    /// Enqueue without waiting. Never drops while the connection is alive; marks the connection
    /// for disconnect if the client falls more than [`HARD_LIMIT_BYTES`] behind.
    pub fn try_send(&self, pkt: Bytes) -> Result<(), Closed> {
        if self.shared.overflow.load(Ordering::Relaxed) {
            return Err(Closed);
        }
        let n = self.shared.queued.fetch_add(pkt.len(), Ordering::Relaxed) + pkt.len();
        if n > HARD_LIMIT_BYTES {
            self.shared.overflow.store(true, Ordering::Relaxed);
        }
        self.inner.send(pkt).map_err(|_| Closed)
    }

    /// Enqueue with backpressure for bulk data (waits while the queue is above the soft limit).
    pub async fn send(&self, pkt: Bytes) -> Result<(), Closed> {
        while self.shared.queued.load(Ordering::Relaxed) > SOFT_LIMIT_BYTES {
            if self.inner.is_closed() {
                return Err(Closed);
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        self.try_send(pkt)
    }

    /// Disconnect once everything queued so far has been sent.
    pub fn close(&self) {
        let _ = self.inner.send(Bytes::new());
    }

    pub fn is_closed(&self) -> bool {
        self.inner.is_closed()
    }

    pub fn queued_bytes(&self) -> usize {
        self.shared.queued.load(Ordering::Relaxed)
    }
}

impl PacketRx {
    pub async fn recv(&mut self) -> Option<Bytes> {
        let p = self.inner.recv().await?;
        self.shared.queued.fetch_sub(p.len(), Ordering::Relaxed);
        Some(p)
    }

    pub fn try_recv(&mut self) -> Option<Bytes> {
        let p = self.inner.try_recv().ok()?;
        self.shared.queued.fetch_sub(p.len(), Ordering::Relaxed);
        Some(p)
    }

    /// The client fell too far behind and must be disconnected.
    pub fn overflowed(&self) -> bool {
        self.shared.overflow.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn never_drops_and_accounts_bytes() {
        let (tx, mut rx) = packet_channel();
        for i in 0..10_000u32 {
            tx.try_send(Bytes::from(i.to_le_bytes().to_vec())).unwrap();
        }
        assert_eq!(tx.queued_bytes(), 40_000);
        let mut n = 0;
        while rx.try_recv().is_some() {
            n += 1;
        }
        assert_eq!(n, 10_000);
        assert_eq!(tx.queued_bytes(), 0);
    }
}
