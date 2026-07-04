//! Watches for a Fast Pair device, then streams its battery levels over RFCOMM.

mod model;
mod source;

use crate::model::{BatteryReport, DeviceState};
use std::io::Write;
use tokio::sync::watch;

// TODO: move to config; channel will become discovered rather than fixed.
const SETTLE_SECS: u64 = 1; // let A2DP claim priority before we open RFCOMM
const RETRY_SECS: u64 = 5;

/// Waybar custom-module output: `text` shows on the bar, `class` drives CSS.
#[derive(serde::Serialize)]
struct WaybarOut {
    text: String,
    class: String,
}

const LEFT_BUD: &str = "\u{100000}";
const RIGHT_BUD: &str = "\u{100001}";
// Fixed accent for the glyphs (via Pango span). The numbers are coloured
// separately by CSS (#custom-buds), so state colours only touch the numbers.
const GLYPH_COLOR: &str = "#7AA2F7"; //"#4ade80" // "#89dceb"

// At or below this percent, either bud flips the pill to the "low" class.
const LOW_PCT: u8 = 30;

/// Map internal state to Waybar's format. Left/right only; empty text when
/// there's nothing to show, which makes Waybar hide the module entirely.
fn to_waybar(state: &DeviceState) -> WaybarOut {
    let Some(b) = state.battery.filter(|_| state.connected) else {
        return WaybarOut {
            text: String::new(),
            class: "disconnected".into(),
        };
    };
    let l = b.left.and_then(|c| c.percent);
    let r = b.right.and_then(|c| c.percent);
    let fmt = |p: Option<u8>| p.map(|v| v.to_string()).unwrap_or_else(|| "-".into());
    let text = format!(
        "<span color='{GLYPH_COLOR}'>{LEFT_BUD}</span> {}  {} <span color='{GLYPH_COLOR}'>{RIGHT_BUD}</span>",
        fmt(l),
        fmt(r)
    );

    let charging =
        b.left.map(|c| c.charging).unwrap_or(false) || b.right.map(|c| c.charging).unwrap_or(false);
    let low = [l, r].into_iter().flatten().any(|p| p <= LOW_PCT);
    let class = if charging {
        "charging"
    } else if low {
        "low"
    } else {
        "connected"
    };
    WaybarOut {
        text,
        class: class.into(),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> bluer::Result<()> {
    let debug = std::env::args().any(|a| a == "--debug");

    let (tx, rx) = watch::channel(DeviceState::disconnected());
    let _sink = tokio::spawn(sink_json(rx));

    let session = bluer::Session::new().await?;
    let adapter = session.default_adapter().await?;
    let mut handle = source::register_profile(&session).await?;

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

        // Show the pill immediately (glyphs, no numbers yet) while we settle and
        // open the stream — the battery values fill in when the first frame lands.
        let _ = tx.send(DeviceState::connected(BatteryReport::default()));

        tokio::time::sleep(std::time::Duration::from_secs(SETTLE_SECS)).await;

        tokio::time::sleep(std::time::Duration::from_secs(SETTLE_SECS)).await;

        if let Err(e) = source::run(&adapter, &mut handle, addr, &tx, debug).await {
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
            if let Ok(line) = serde_json::to_string(&to_waybar(&state)) {
                println!("{line}");
                let _ = std::io::stdout().flush();
            }
        }
        if rx.changed().await.is_err() {
            break;
        }
    }
}
