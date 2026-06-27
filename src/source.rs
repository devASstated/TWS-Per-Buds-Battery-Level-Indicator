//! The only Bluetooth-touching module: opens the Fast Pair RFCOMM channel and
//! turns incoming frames into `DeviceState` updates published to the bus.

use crate::model::{self, BatteryReport, DeviceState};
use bluer::rfcomm::{SocketAddr, Stream};
use bluer::Address;
use bluer::{Device, DeviceEvent, DeviceProperty};
use futures_util::StreamExt;
use tokio::io::AsyncReadExt;
use tokio::sync::watch;

/// True for errors that just mean "the buds went away", as opposed to real faults.
fn is_disconnect(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::*;
    matches!(
        e.kind(),
        ConnectionReset | ConnectionAborted | NotConnected | BrokenPipe | UnexpectedEof
    )
}

/// Block until `device` reports Connected = true.
/// Returns immediately if it is already connected (events only fire on change,
/// so we must check current state first or we'd wait for an event that already happened).
pub async fn wait_until_connected(device: &Device, debug: bool) -> bluer::Result<()> {
    if device.is_connected().await? {
        if debug {
            eprintln!("[wait] already connected");
        }
        return Ok(());
    }
    if debug {
        eprintln!("[wait] waiting for Connected=true");
    }
    let mut events = device.events().await?;
    while let Some(ev) = events.next().await {
        if let DeviceEvent::PropertyChanged(DeviceProperty::Connected(true)) = ev {
            if debug {
                eprintln!("[wait] connected");
            }
            return Ok(());
        }
    }
    // Stream ended without a connect (device removed from BlueZ, adapter off, etc.)
    Ok(())
}

/// Connect to `addr` on the given RFCOMM `channel`, read the Fast Pair Message
/// Stream, and publish each battery update to `tx`. Returns when the stream
/// closes (buds disconnect) — the supervisor is responsible for retrying.

pub async fn run(
    addr: Address,
    channel: u8,
    tx: watch::Sender<DeviceState>,
    debug: bool,
) -> std::io::Result<()> {
    let sa = SocketAddr::new(addr, channel);
    if debug {
        eprintln!("[source] connecting to {addr} channel {channel}");
    }
    let mut stream = Stream::connect(sa).await?;
    if debug {
        eprintln!("[source] connected");
    }

    // Accumulator across reads: a single Fast Pair frame may span recv()
    // boundaries, and one read may contain several frames.
    let mut buf: Vec<u8> = Vec::with_capacity(512);
    let mut chunk = [0u8; 256];
    // Coalesce the latest values across frames so a 1-byte "overall" update
    // doesn't wipe a previously seen per-bud split, and vice versa.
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
            Err(e) => return Err(e), // unexpected — let it bubble up
        };
        if n == 0 {
            let _ = tx.send(DeviceState::disconnected());
            if debug {
                eprintln!("[source] stream closed (EOF)");
            }
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);

        while let Some((frame, used)) = model::try_parse_frame(&buf) {
            if debug {
                eprintln!(
                    "[source] frame group={} code={} payload={:02x?}",
                    frame.group, frame.code, frame.payload
                );
            }
            if let Some(report) = model::battery_from_frame(&frame) {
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
