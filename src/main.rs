//! Watches for a Fast Pair device, then streams its battery levels over RFCOMM.

mod model;
mod source;

use crate::model::DeviceState;
use std::io::Write;
use tokio::sync::watch;

// TODO: move to config; channel will become discovered rather than fixed.
const FASTPAIR_CHANNEL: u8 = 17;
const SETTLE_SECS: u64 = 3; // let A2DP claim priority before we open RFCOMM
const RETRY_SECS: u64 = 5;

#[tokio::main(flavor = "current_thread")]
async fn main() -> bluer::Result<()> {
    let debug = std::env::args().any(|a| a == "--debug");

    let (tx, rx) = watch::channel(DeviceState::disconnected());
    let _sink = tokio::spawn(sink_json(rx));

    let session = bluer::Session::new().await?;
    let adapter = session.default_adapter().await?;

    loop {
        let addr = match source::wait_for_candidate(&adapter, debug).await {
            Ok(addr) => addr,
            Err(e) => {
                if debug {
                    eprintln!("[supervisor] wait error: {e}");
                }
                tokio::time::sleep(std::time::Duration::from_secs(RETRY_SECS)).await;
                continue;
            }
        };

        tokio::time::sleep(std::time::Duration::from_secs(SETTLE_SECS)).await;

        if let Err(e) = source::run(addr, FASTPAIR_CHANNEL, tx.clone(), debug).await {
            if debug {
                eprintln!("[supervisor] source error: {e}");
            }
        }

        let _ = tx.send(DeviceState::disconnected());
    }
}

/// Write each state change to stdout as a JSON line for Waybar to read.
async fn sink_json(mut rx: watch::Receiver<DeviceState>) {
    loop {
        {
            let state = rx.borrow_and_update().clone();
            if let Ok(line) = serde_json::to_string(&state) {
                println!("{line}");
                let _ = std::io::stdout().flush();
            }
        }
        if rx.changed().await.is_err() {
            break;
        }
    }
}
