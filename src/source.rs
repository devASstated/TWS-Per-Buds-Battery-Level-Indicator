//! RFCOMM connection and frame reading. The only module that touches Bluetooth.

use crate::model::{self, BatteryReport, DeviceState};
use bluer::rfcomm::{Profile, ProfileHandle, Role};
use bluer::{Adapter, Address, Session, Uuid};
use futures_util::StreamExt;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::sync::watch;
use tokio::time::timeout;

const FASTPAIR_MESSAGE_STREAM: &str = "df21fe2c-2515-4fdb-8886-f12c4d67927c";
// How long to wait for BlueZ to hand us the stream after we trigger the connect.
const TRIGGER_WAIT: Duration = Duration::from_secs(6);

fn fastpair_uuid() -> Uuid {
    FASTPAIR_MESSAGE_STREAM.parse().expect("valid UUID literal")
}

/// Connected devices advertising the Message Stream UUID.
pub async fn find_fastpair_candidates(
    adapter: &Adapter,
    debug: bool,
) -> bluer::Result<Vec<Address>> {
    let target = fastpair_uuid();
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
    if let Some(addr) = find_fastpair_candidates(adapter, debug)
        .await?
        .into_iter()
        .next()
    {
        return Ok(addr);
    }
    if debug {
        eprintln!("[scan] no candidate yet; watching adapter events");
    }

    let mut events = adapter.events().await?;
    while events.next().await.is_some() {
        if let Some(addr) = find_fastpair_candidates(adapter, debug)
            .await?
            .into_iter()
            .next()
        {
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

/// Register a client profile for the Fast Pair Message Stream. BlueZ resolves
/// the RFCOMM channel from the device's SDP records when we trigger a connect,
/// so this works for any Fast Pair device regardless of which channel it uses.
pub async fn register_profile(session: &Session) -> bluer::Result<ProfileHandle> {
    let profile = Profile {
        uuid: fastpair_uuid(),
        role: Some(Role::Client),
        require_authentication: Some(false),
        require_authorization: Some(false),
        auto_connect: Some(false),
        ..Default::default()
    };
    session.register_profile(profile).await
}

/// Trigger BlueZ to connect the message stream for `addr`, accept the brokered
/// connection off `handle`, and read battery frames into `tx` until the device
/// disconnects. The supervisor handles waiting for the next connection.
pub async fn run(
    adapter: &Adapter,
    handle: &mut ProfileHandle,
    addr: Address,
    tx: &watch::Sender<DeviceState>,
    debug: bool,
) -> bluer::Result<()> {
    // connect_profile reliably reports br-connection-refused even when it works
    // — BlueZ still brokers the stream to our handle. Log and ignore.
    let dev = adapter.device(addr)?;
    if let Err(e) = dev.connect_profile(&fastpair_uuid()).await {
        if debug {
            eprintln!("[source] connect_profile (ignored): {e}");
        }
    }

    // Accept the brokered stream, bounded so a genuinely failed trigger can't
    // hang the supervisor.
    let mut stream = match timeout(TRIGGER_WAIT, handle.next()).await {
        Ok(Some(req)) => {
            if debug {
                eprintln!("[source] stream from {}", req.device());
            }
            req.accept()?
        }
        Ok(None) => {
            if debug {
                eprintln!("[source] profile handle closed");
            }
            return Ok(());
        }
        Err(_) => {
            if debug {
                eprintln!("[source] no stream within {TRIGGER_WAIT:?}");
            }
            return Ok(());
        }
    };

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
            Err(e) => return Err(e.into()),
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

/// Errors that just mean the buds went away, not an actual fault.
fn is_disconnect(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::*;
    matches!(
        e.kind(),
        ConnectionReset | ConnectionAborted | NotConnected | BrokenPipe | UnexpectedEof
    )
}
