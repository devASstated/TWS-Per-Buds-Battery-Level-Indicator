//Phase 1: prove Fast Pair frames -> structured JSON.
mod model;
mod source;

use bluer::Address;
use std::io::Write;
use tokio::sync::watch;

use crate::model::DeviceState;

// TODO(config): move these into a TOML config module.
const FASTPAIR_CHANNEL: u8 = 17;
const SETTLE_SECS: u64 = 3; // wait before grabbing RFCOMM, so A2DP wins priority
const RETRY_SECS: u64 = 5; // backoff between reconnection attempts

#[tokio::main(flavor = "current_thread")]
async fn main() -> bluer::Result<()> {
    let debug = std::env::args().any(|a| a == "--debug");
    // First non-flag argument is the buds' MAC, e.g. A2:7D:4F:91:3C:B8
    let mac = std::env::args()
        .skip(1)
        .find(|a| !a.starts_with("--"))
        .expect("usage: budbar <MAC> [--debug]");
    let addr: Address = mac.parse().expect("invalid MAC address");
    // The bus: holds the latest device state. Edge-driven consumers await
    // `.changed()`; future poll-driven ones (e.g. a 30-min notifier) read
    // `.borrow()` on a timer.
    let (tx, rx) = watch::channel(DeviceState::disconnected());

    // Sink (Phase 1): emit the structured state as one JSON line per change.
    let _sink = tokio::spawn(sink_json(rx));

    let session = bluer::Session::new().await?;
    let adapter = session.default_adapter().await?;
    let device = adapter.device(addr)?;

    // Supervisor: keep (re)connecting to the buds for the life of the daemon.
    // Each iteration is one connected session; when it ends (disconnect/dock),
    // we publish disconnected, wait, and try again.
    loop {
        // Passive wait — costs nothing until the buds actually connect.
        if let Err(e) = source::wait_until_connected(&device, debug).await {
            if debug {
                eprintln!("[supervisor] wait error: {e}");
            }
            tokio::time::sleep(std::time::Duration::from_secs(RETRY_SECS)).await;
            continue;
        }

        // Buds are connected. Let audio claim priority before we attach.
        tokio::time::sleep(std::time::Duration::from_secs(SETTLE_SECS)).await;

        // Attach and read live updates until the stream drops.
        if let Err(e) = source::run(addr, FASTPAIR_CHANNEL, tx.clone(), debug).await {
            if debug {
                eprintln!("[supervisor] source error: {e}");
            }
        }

        // Session ended (disconnect/dock). Publish disconnected and loop back to waiting.
        let _ = tx.send(DeviceState::disconnected());
    }
}

/// Phase-1 sink: serialize each new `DeviceState` to a flushed JSON line.
async fn sink_json(mut rx: watch::Receiver<DeviceState>) {
    loop {
        // Print the current value first, then wait for changes.
        {
            let state = rx.borrow_and_update().clone();
            if let Ok(line) = serde_json::to_string(&state) {
                println!("{line}");
                let _ = std::io::stdout().flush();
            }
        }
        if rx.changed().await.is_err() {
            break; // sender dropped
        }
    }
}
