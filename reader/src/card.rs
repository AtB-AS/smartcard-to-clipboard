//! Reading the travel card number over PC/SC.
//!
//! The card is a MIFARE DESFire with application 578000, whose file 0C is
//! readable without any key. Bytes 4–7 of that file are the card serial as a
//! big-endian u32. The printed card number is
//! `"1616" + serial zero-padded to 11 digits + Luhn check digit`.
//! This was worked out from three cards (2018 and 2022 production); there is no
//! spec behind it.

use std::ffi::{CStr, CString};
use std::fmt;
use std::thread::sleep;
use std::time::Duration;

use pcsc::{Card, Context, Protocols, ReaderState, Scope, ShareMode, State};

/// AID 578000, as sent on the wire (little-endian).
const APP_ID: [u8; 3] = [0x00, 0x80, 0x57];
const PUBLIC_FILE: u8 = 0x0C;

/// Serial lengths the registration form accepts.
pub const ACCEPTED_SERIAL_DIGITS: std::ops::RangeInclusive<usize> = 8..=9;

// MARK: - Number formats

pub fn serial_from_public_file(data: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(4..8)?.try_into().ok()?))
}

pub fn luhn_digit(digits: &str) -> u32 {
    let sum: u32 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let d = u32::from(b - b'0');
            if i % 2 == 0 {
                let x = d * 2;
                if x > 9 { x - 9 } else { x }
            } else {
                d
            }
        })
        .sum();
    (10 - sum % 10) % 10
}

/// The 16-digit number printed on the card, without spaces.
pub fn full_number(serial: u32) -> String {
    let body = format!("1616{serial:011}");
    let check = luhn_digit(&body);
    format!("{body}{check}")
}

/// Groups a 16-digit number like the print on the card: `1616 0001 20117373`.
pub fn group(full: &str) -> String {
    format!("{} {} {}", &full[..4], &full[4..8], &full[8..])
}

/// A serial whose length the registration form won't accept.
#[derive(Debug, PartialEq, Eq)]
pub struct UnexpectedSerialLength {
    pub serial: String,
}

/// What to put on the clipboard. Refuses serials the form won't accept.
pub fn text_to_copy(serial: u32, full: bool) -> Result<String, UnexpectedSerialLength> {
    if full {
        return Ok(full_number(serial));
    }
    let text = serial.to_string();
    if ACCEPTED_SERIAL_DIGITS.contains(&text.len()) {
        Ok(text)
    } else {
        Err(UnexpectedSerialLength { serial: text })
    }
}

// MARK: - Card commands

#[derive(Debug)]
enum CardError {
    Pcsc(pcsc::Error),
    ShortResponse,
    Iso(u8, u8),
    Desfire(u8),
}

impl fmt::Display for CardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CardError::Pcsc(e) => write!(f, "{e}"),
            CardError::ShortResponse => write!(f, "card sent a truncated response"),
            CardError::Iso(a, b) => write!(f, "card returned SW {a:02X} {b:02X}"),
            CardError::Desfire(s) => write!(f, "card returned DESFire status {s:02X}"),
        }
    }
}

/// Sends a DESFire native command (wrapped in ISO 7816, CLA 90), following
/// 91 AF "more data" frames.
fn desfire(card: &Card, cmd: u8, params: &[u8]) -> Result<Vec<u8>, CardError> {
    let mut apdu = vec![0x90, cmd, 0x00, 0x00];
    if !params.is_empty() {
        apdu.push(params.len() as u8);
        apdu.extend_from_slice(params);
    }
    apdu.push(0x00);

    let mut out = Vec::new();
    let mut buf = [0u8; pcsc::MAX_BUFFER_SIZE];
    loop {
        let resp = card.transmit(&apdu, &mut buf).map_err(CardError::Pcsc)?;
        if resp.len() < 2 {
            return Err(CardError::ShortResponse);
        }
        let (data, sw) = resp.split_at(resp.len() - 2);
        out.extend_from_slice(data);
        match (sw[0], sw[1]) {
            (0x91, 0x00) => return Ok(out),
            (0x91, 0xAF) => apdu = vec![0x90, 0xAF, 0x00, 0x00, 0x00],
            (0x91, s) => return Err(CardError::Desfire(s)),
            (a, b) => return Err(CardError::Iso(a, b)),
        }
    }
}

/// Why a presented card couldn't be read. Details are technical (for logs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// The card has no AtB application.
    NotTravelCard,
    /// The card stopped answering, usually because it moved.
    LostContact(String),
    /// The card answered, but reading the number failed.
    ReadFailed(String),
    /// The public file was shorter than expected.
    DataTooShort,
    /// Couldn't open a connection to the card at all.
    ConnectFailed(String),
}

pub fn read_serial(card: &Card) -> Result<u32, ReadError> {
    match desfire(card, 0x5A, &APP_ID) {
        Ok(_) => {}
        Err(CardError::Pcsc(e)) => return Err(ReadError::LostContact(e.to_string())),
        Err(_) => return Err(ReadError::NotTravelCard),
    }
    let data = desfire(card, 0xBD, &[PUBLIC_FILE, 0, 0, 0, 0, 0, 0])
        .map_err(|e| ReadError::ReadFailed(e.to_string()))?;
    serial_from_public_file(&data).ok_or(ReadError::DataTooShort)
}

// MARK: - Watching readers

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReaderStatus {
    NoReader,
    Waiting,
    /// The OS smart card service is unavailable; details for logs.
    ServiceUnavailable(String),
}

pub enum Event {
    Status(ReaderStatus),
    /// A card was read.
    Read { serial: u32 },
    /// A card was presented but couldn't be read.
    Error(ReadError),
}

/// Watches all readers and reports every card insertion. Handles readers
/// being plugged in and out, and the smart card service restarting
/// (Windows stops it when the last reader is unplugged).
/// Returns when `on_event` returns `false`.
pub fn watch(mut on_event: impl FnMut(Event) -> bool) {
    loop {
        match watch_with_context(&mut on_event) {
            Ok(()) => return,
            Err(e) => {
                if !on_event(Event::Status(ReaderStatus::ServiceUnavailable(e.to_string()))) {
                    return;
                }
                sleep(Duration::from_secs(2));
            }
        }
    }
}

fn watch_with_context(on_event: &mut impl FnMut(Event) -> bool) -> Result<(), pcsc::Error> {
    let ctx = Context::establish(Scope::User)?;
    let mut names_buf = vec![0u8; 4096];
    let mut states: Vec<ReaderState> = Vec::new();
    let mut last_status: Option<ReaderStatus> = None;

    loop {
        let names: Vec<CString> = match ctx.list_readers(&mut names_buf) {
            Ok(names) => names.map(CStr::to_owned).collect(),
            Err(pcsc::Error::NoReadersAvailable) => Vec::new(),
            Err(e) => return Err(e),
        };
        states.retain(|s| names.iter().any(|n| n.as_c_str() == s.name()));
        for name in &names {
            if !states.iter().any(|s| s.name() == name.as_c_str()) {
                states.push(ReaderState::new(name.clone(), State::UNAWARE));
            }
        }

        let status = if names.is_empty() { ReaderStatus::NoReader } else { ReaderStatus::Waiting };
        if last_status.as_ref() != Some(&status) {
            last_status = Some(status.clone());
            if !on_event(Event::Status(status)) {
                return Ok(());
            }
        }

        if states.is_empty() {
            sleep(Duration::from_secs(1));
            continue;
        }

        // Short timeout so newly plugged-in readers are picked up without
        // relying on PnP notifications (not supported on macOS).
        match ctx.get_status_change(Duration::from_secs(1), &mut states) {
            Ok(()) => {}
            Err(pcsc::Error::Timeout) => continue,
            Err(e) => return Err(e),
        }

        for state in &mut states {
            let was = state.current_state();
            let now = state.event_state();
            let readable = |s: State| s.contains(State::PRESENT) && !s.contains(State::MUTE);
            if readable(now) && !readable(was) {
                let event = match ctx.connect(state.name(), ShareMode::Shared, Protocols::ANY) {
                    Ok(card) => match read_serial(&card) {
                        Ok(serial) => Event::Read { serial },
                        Err(e) => Event::Error(e),
                    },
                    Err(e) => Event::Error(ReadError::ConnectFailed(e.to_string())),
                };
                if !on_event(event) {
                    return Ok(());
                }
            }
            state.sync_current_state();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Public file 0C from real cards, with the number printed on each.
    const CARDS: [([u8; 16], u32, &str); 3] = [
        (
            [0x90, 0x80, 0x00, 0x02, 0x00, 0xB7, 0x48, 0xD9, 0xB6, 0x9C, 0x00, 0x28, 0x00, 0x02, 0x80, 0x40],
            12011737,
            "1616000120117373",
        ),
        (
            [0x90, 0x80, 0x00, 0x02, 0x00, 0xB7, 0x48, 0xD1, 0xB6, 0x9C, 0x00, 0x28, 0x00, 0x02, 0x80, 0x40],
            12011729,
            "1616000120117290",
        ),
        (
            [0x90, 0x80, 0x00, 0x02, 0x24, 0x41, 0x0E, 0x3D, 0xB6, 0x9C, 0x00, 0x28, 0x00, 0x02, 0x80, 0x40],
            608243261,
            "1616006082432619",
        ),
    ];

    #[test]
    fn serial_comes_from_bytes_4_to_7() {
        for (file, serial, _) in CARDS {
            assert_eq!(serial_from_public_file(&file), Some(serial));
        }
    }

    #[test]
    fn full_number_matches_print() {
        for (_, serial, printed) in CARDS {
            assert_eq!(full_number(serial), printed);
        }
    }

    #[test]
    fn short_file_is_rejected() {
        assert_eq!(serial_from_public_file(&[0x90, 0x80, 0x00, 0x02, 0x00]), None);
    }

    #[test]
    fn serial_length_is_checked() {
        assert_eq!(text_to_copy(12011737, false).unwrap(), "12011737");
        assert_eq!(text_to_copy(608243261, false).unwrap(), "608243261");
        assert!(text_to_copy(1234567, false).is_err());
        assert!(text_to_copy(1_234_567_890, false).is_err());
        assert_eq!(text_to_copy(1234567, true).unwrap(), full_number(1234567));
    }

    #[test]
    fn grouping() {
        assert_eq!(group("1616000120117373"), "1616 0001 20117373");
    }
}
