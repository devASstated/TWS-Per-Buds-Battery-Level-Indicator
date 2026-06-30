//! RFCOMM connection and frame reading. The only module that touches Bluetooth.

use crate::model::{self, BatteryReport, DeviceState};
use bluer::rfcomm::{SocketAddr, Stream};
use bluer::{Adapter, Address, Uuid};
use futures_util::StreamExt;
use tokio::io::AsyncReadExt;
use tokio::sync::watch;

/// Fast Pair Message Stream RFCOMM service UUID. More specific than the general
/// Fast Pair UUID (0xFE2C), so it matches earbuds but not Fast Pair keyboards/mice.
const FASTPAIR_MESSAGE_STREAM: &str = "df21fe2c-2515-4fdb-8886-f12c4d67927c";

/// Connected devices advertising the Message Stream UUID.
pub async fn find_fastpair_candidates(adapter: &Adapter, debug: bool) -> bluer::Result<Vec<Address>> {
    let target: Uuid = FASTPAIR_MESSAGE_STREAM.parse().expect("valid UUID literal");
    let mut candidates = Vec::new();

    for addr in adapter.device_addresses().await? {
        let dev = adapter.device(addr)?;
        // is_connected gates on a link to this adapter, so buds paired to some
        // other machine nearby never count.
        if !dev.is_connected().await? {
            continue;
        }
        if debug {
            eprintln!("[scan] connected {addr}");
        }
        let uuids = dev.uuids().await?.unwrap_or_default();
        if uuids.contains(&target) {
            candidates.push(addr);
        }
    }
    Ok(candidates)
}

/// Block until a Fast Pair device is connected, then return its address.
///
/// Scans current state first so a device already connected at startup is caught,
/// then re-scans on every adapter event until one shows up.
pub async fn wait_for_candidate(adapter: &Adapter, debug: bool) -> bluer::Result<Address> {
    if let Some(addr) = find_fastpair_candidates(adapter, debug).await?.into_iter().next() {
        return Ok(addr);
    }
    if debug {
        eprintln!("[scan] no candidate yet; watching adapter events");
    }

    let mut events = adapter.events().await?;
    while events.next().await.is_some() {
        if let Some(addr) = find_fastpair_candidates(adapter, debug).await?.into_iter().next() {
            return Ok(addr);
        }
    }

    // The event stream only ends if the adapter disappears. Surface it so the
    // supervisor backs off and retries rather than spinning.
    Err(bluer::Error::from(std::io::Error::new(
        std::io::ErrorKind::Other,
        "adapter event stream ended",
    )))
}

/// Open the RFCOMM channel, read the Message Stream, and push battery updates to
/// `tx`. Returns when the connection drops; the supervisor handles reconnecting.
pub async fn run(addr: Address, channel: u8, tx: watch::Sender<DeviceState>, debug: bool) -> std::io::Result<()> {
    let sa = SocketAddr::new(addr, channel);
    if debug {
        eprintln!("[source] connecting to {addr} channel {channel}");
    }
    let mut stream = Stream::connect(sa).await?;
    if debug {
        eprintln!("[source] connected");
    }

    // Frames don't line up with reads: one read may hold several or half of one,
    // so accumulate and parse whatever complete frames are available.
    let mut buf: Vec<u8> = Vec::with_capacity(512);
    let mut chunk = [0u8; 256];
    let mut latest = BatteryReport::default();

    loop {
        let n = match stream.read(&mut chunk).await {
            Ok(n) => n,
            Err(e) if is_disconnect(&e) => {
                if debug {
                    eprintln!("[source] disconnected: {e}");
                }
                let _ = tx.send(DeviceState::disconnected());
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        if n == 0 {
            let _ = tx.send(DeviceState::disconnected());
            if debug {
                eprintln!("[source] stream closed");
            }
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);

        while let Some((frame, used)) = model::try_parse_frame(&buf) {
            if debug {
                eprintln!("[source] frame group={} code={} payload={:02x?}", frame.group, frame.code, frame.payload);
            }
            if let Some(report) = model::battery_from_frame(&frame) {
                // Keep the overall and per-bud values independent so a single-byte
                // update doesn't wipe a left/right/case split we already have.
                if report.left.is_some() {
                    latest.left = report.left;
                    latest.right = report.right;
                    latest.case = report.case;
                }
                if report.overall.is_some() {
                    latest.overall = report.overall;
                }
                let _ = tx.send(DeviceState::connected(latest));
            }
            buf.drain(..used);
        }
    }
}

/// Errors that just mean the buds went away, not an actual fault.
fn is_disconnect(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::*;
    matches!(
        e.kind(),
        ConnectionReset | ConnectionAborted | NotConnected | BrokenPipe | UnexpectedEof
    )
}
