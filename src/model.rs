//! Fast Pair Message Stream decoding. Pure logic, no I/O.

use serde::Serialize;

/// Battery state for one component: an earbud or the case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Component {
    /// 0-100, or None when the component reports 0x7f (absent / unknown).
    pub percent: Option<u8>,
    pub charging: bool,
}

impl Component {
    fn from_byte(b: u8) -> Self {
        // Top bit is the charging flag, low 7 bits are the level.
        let level = b & 0x7f;
        Component {
            percent: if level == 0x7f { None } else { Some(level) },
            charging: b & 0x80 != 0,
        }
    }
}

/// A 1-byte payload carries a single `overall` value; a 3-byte payload carries
/// the left/right/case split.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
pub struct BatteryReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<Component>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<Component>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub case: Option<Component>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overall: Option<Component>,
}

/// Serialized to the sink, e.g. {"connected":true,"battery":{...}}.
#[derive(Debug, Clone, Serialize)]
pub struct DeviceState {
    pub connected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battery: Option<BatteryReport>,
}

impl DeviceState {
    pub fn disconnected() -> Self {
        DeviceState { connected: false, battery: None }
    }
    pub fn connected(report: BatteryReport) -> Self {
        DeviceState { connected: true, battery: Some(report) }
    }
}

/// One Message Stream frame: group, code, 16-bit big-endian length, payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub group: u8,
    pub code: u8,
    pub payload: Vec<u8>,
}

/// Pull one frame off the front of `buf`, returning it and its length in bytes.
/// None means `buf` doesn't hold a complete frame yet.
pub fn try_parse_frame(buf: &[u8]) -> Option<(Frame, usize)> {
    if buf.len() < 4 {
        return None;
    }
    let group = buf[0];
    let code = buf[1];
    let length = u16::from_be_bytes([buf[2], buf[3]]) as usize;
    let total = 4 + length;
    if buf.len() < total {
        return None;
    }
    Some((Frame { group, code, payload: buf[4..total].to_vec() }, total))
}

/// Battery lives in group 3, code 3. Anything else is some other event.
pub fn battery_from_frame(frame: &Frame) -> Option<BatteryReport> {
    if frame.group != 3 || frame.code != 3 {
        return None;
    }
    match frame.payload.len() {
        1 => Some(BatteryReport {
            overall: Some(Component::from_byte(frame.payload[0])),
            ..Default::default()
        }),
        3 => Some(BatteryReport {
            left: Some(Component::from_byte(frame.payload[0])),
            right: Some(Component::from_byte(frame.payload[1])),
            case: Some(Component::from_byte(frame.payload[2])),
            ..Default::default()
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_level_and_charging() {
        assert_eq!(Component::from_byte(90), Component { percent: Some(90), charging: false });
        assert_eq!(Component::from_byte(0x80 | 88), Component { percent: Some(88), charging: true });
        assert_eq!(Component::from_byte(0x7f), Component { percent: None, charging: false });
    }

    #[test]
    fn parses_three_byte_battery_frame() {
        let raw = [3u8, 3, 0x00, 0x03, 90, 90, 0x7f];
        let (frame, used) = try_parse_frame(&raw).unwrap();
        assert_eq!(used, 7);
        let r = battery_from_frame(&frame).unwrap();
        assert_eq!(r.left.unwrap().percent, Some(90));
        assert_eq!(r.right.unwrap().percent, Some(90));
        assert_eq!(r.case.unwrap().percent, None);
    }

    #[test]
    fn incomplete_frame_yields_none() {
        assert!(try_parse_frame(&[3, 3, 0x00]).is_none());
        assert!(try_parse_frame(&[3, 3, 0x00, 0x03, 90]).is_none());
    }

    #[test]
    fn non_battery_frame_ignored() {
        let raw = [1u8, 1, 0x00, 0x01, 0x42];
        let (frame, _) = try_parse_frame(&raw).unwrap();
        assert!(battery_from_frame(&frame).is_none());
    }
}
