//! Private, bounded transport for the release PTY workload. Exercise the real
//! upgrade, send deadline and resume handler without binding a network port.
use super::{FrameContext, PtyAdapterHandle, PtyAdapterResolution, PTY_CHECKPOINT_MAX_BYTES};
use crate::http::{test_router_with_gates, HttpBridgeRequest};
use crate::pty_broker::BrokeredPane;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Instant;
use tokio::io::DuplexStream;
use tokio::sync::mpsc;
use tokio::task::JoinSet;

pub const PIPE_BYTES: usize = 4096;

struct Connections(mpsc::Receiver<DuplexStream>);

impl axum::serve::Listener for Connections {
    type Io = DuplexStream;
    type Addr = ();

    async fn accept(&mut self) -> (Self::Io, ()) {
        match self.0.recv().await {
            Some(stream) => (stream, ()),
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> std::io::Result<()> {
        Ok(())
    }
}

/// One fixture router for the stalled connection and subsequent retries.
/// The bridge resolves the synthetic pane only. Never dispatch control.
pub struct ObserverServer {
    connections: mpsc::Sender<DuplexStream>,
    // Dropping the fixture aborts both the listener and the bridge.
    _tasks: JoinSet<()>,
}

impl ObserverServer {
    pub async fn connect(&self) -> DuplexStream {
        let (client, server) = tokio::io::duplex(PIPE_BYTES);
        self.connections.send(server).await.unwrap();
        client
    }
}

pub fn serve(pane: Arc<BrokeredPane>) -> ObserverServer {
    let mut tasks = JoinSet::new();
    let (app, mut bridge) = test_router_with_gates(true, true);
    let (tx, rx) = mpsc::channel(1);
    tasks.spawn(async move {
        axum::serve(Connections(rx), app).await.unwrap();
    });
    tasks.spawn(async move {
        while let Some(request) = bridge.recv().await {
            if let HttpBridgeRequest::ResolvePtyAdapter {
                tab_id: 1,
                pane_id: 1,
                reply,
            } = request
            {
                let (cols, rows) = pane.with_model(|model| model.dimensions());
                let _ = reply.send(PtyAdapterResolution::Brokered(PtyAdapterHandle {
                    pane: pane.clone(),
                    cols: cols as u16,
                    rows: rows as u16,
                }));
            }
        }
    });
    ObserverServer {
        connections: tx,
        _tasks: tasks,
    }
}

/// Sample a quiescent pane. The checkpoint already includes a hash. Time
/// another hash under the same pane lock separately for attribution.
pub fn checkpoint_cost(pane: &BrokeredPane) -> Value {
    let before = Instant::now();
    let (seq, checkpoint) = pane.bounded_checkpoint(PTY_CHECKPOINT_MAX_BYTES).unwrap();
    let checkpoint_ns = before.elapsed().as_nanos();
    let before = Instant::now();
    let (wait_ns, hash_ns, hash) = pane.with_model(|model| {
        let wait = before.elapsed();
        let start = Instant::now();
        let hash = model.state_hash().unwrap();
        (wait.as_nanos(), start.elapsed().as_nanos(), hash)
    });
    assert_eq!(hash, checkpoint.state_hash);
    let ctx = FrameContext {
        runtime_id: "00000000-0000-4000-8000-000000000000".into(),
        session_name: "profile".into(),
        tab_id: "1".into(),
        pane_id: "1".into(),
        epoch: pane.epoch().to_string(),
    };
    let start = Instant::now();
    let frame = ctx.checkpoint_frame(seq, &checkpoint);
    let encoded = frame.to_string();
    let serialize_ns = start.elapsed().as_nanos();
    json!({
        "checkpoint_ns": checkpoint_ns, "hash_lock_wait_ns": wait_ns,
        "hash_under_lock_ns": hash_ns, "serialize_ns": serialize_ns,
        "ansi_bytes": checkpoint.ansi.len(), "ansi_capacity": checkpoint.ansi.capacity(),
        "base64_bytes": frame["checkpoint"]["ansi_base64"].as_str().unwrap().len(),
        "json_bytes": encoded.len(), "json_capacity": encoded.capacity(),
    })
}
