//! User-facing text in Norwegian (bokmål) and English.
//!
//! Log messages stay in English; everything shown to the user goes through
//! [`Lang::t`].

use crate::card::{ReadError, ReaderStatus, UnexpectedSerialLength, ACCEPTED_SERIAL_DIGITS};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Nb,
    En,
}

/// The user's language setting.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LangChoice {
    /// Follow the operating system's language (the default).
    System,
    Fixed(Lang),
}

impl LangChoice {
    pub fn resolve(self) -> Lang {
        match self {
            LangChoice::System => system_lang(),
            LangChoice::Fixed(lang) => lang,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            LangChoice::System => "system",
            LangChoice::Fixed(Lang::Nb) => "nb",
            LangChoice::Fixed(Lang::En) => "en",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "system" => Some(LangChoice::System),
            "nb" => Some(LangChoice::Fixed(Lang::Nb)),
            "en" => Some(LangChoice::Fixed(Lang::En)),
            _ => None,
        }
    }
}

/// Norwegian for any Norwegian locale (bokmål, nynorsk or plain "no"),
/// English for everything else.
pub fn lang_from_locale(locale: &str) -> Lang {
    let primary = locale.split(['-', '_', '.']).next().unwrap_or("").to_ascii_lowercase();
    match primary.as_str() {
        "nb" | "nn" | "no" => Lang::Nb,
        _ => Lang::En,
    }
}

pub fn system_lang() -> Lang {
    sys_locale::get_locale().map_or(Lang::En, |l| lang_from_locale(&l))
}

/// Every piece of text the user can see.
pub enum Msg<'a> {
    // Menu
    Starting,
    NothingCopied,
    LastCopied(&'a str),
    CopyFull,
    StartAtLogin,
    SystemLanguage,
    Quit,
    TooltipLastCopied(&'a str),
    // Reader status
    Status(&'a ReaderStatus),
    // Notifications
    CopiedTitle(&'a str),
    CopiedBody,
    ReadFailedTitle,
    ReadError(&'a ReadError),
    UnexpectedNumberTitle,
    UnexpectedSerial(&'a UnexpectedSerialLength),
    CopyFailedTitle,
    AutostartFailedTitle,
}

/// Always bilingual, so someone stuck in the wrong language can still find it.
pub const LANGUAGE_MENU: &str = "Språk / Language";
/// Language names are shown in their own language.
pub const NORWEGIAN: &str = "Norsk";
pub const ENGLISH: &str = "English";

impl Lang {
    pub fn t(self, msg: Msg) -> String {
        use Lang::{En, Nb};
        let (min, max) = (ACCEPTED_SERIAL_DIGITS.start(), ACCEPTED_SERIAL_DIGITS.end());
        match (self, msg) {
            (Nb, Msg::Starting) => "Starter…".into(),
            (En, Msg::Starting) => "Starting…".into(),
            (Nb, Msg::NothingCopied) => "Ingenting kopiert ennå".into(),
            (En, Msg::NothingCopied) => "Nothing copied yet".into(),
            (Nb, Msg::LastCopied(n)) => format!("Sist kopiert: {n}"),
            (En, Msg::LastCopied(n)) => format!("Last copied: {n}"),
            (Nb, Msg::CopyFull) => "Kopier hele kortnummeret (16 sifre)".into(),
            (En, Msg::CopyFull) => "Copy full card number (16 digits)".into(),
            (Nb, Msg::StartAtLogin) => "Start automatisk ved innlogging".into(),
            (En, Msg::StartAtLogin) => "Start automatically at login".into(),
            (Nb, Msg::SystemLanguage) => "Systemspråk".into(),
            (En, Msg::SystemLanguage) => "System language".into(),
            (Nb, Msg::Quit) => "Avslutt".into(),
            (En, Msg::Quit) => "Quit".into(),
            (Nb, Msg::TooltipLastCopied(n)) => format!("{} – sist kopiert {n}", crate::APP_NAME),
            (En, Msg::TooltipLastCopied(n)) => format!("{} – last copied {n}", crate::APP_NAME),

            (Nb, Msg::Status(ReaderStatus::NoReader)) => "Ingen kortleser tilkoblet".into(),
            (En, Msg::Status(ReaderStatus::NoReader)) => "No card reader connected".into(),
            (Nb, Msg::Status(ReaderStatus::Waiting)) => "Venter på kort…".into(),
            (En, Msg::Status(ReaderStatus::Waiting)) => "Waiting for card…".into(),
            (Nb, Msg::Status(ReaderStatus::ServiceUnavailable(_))) => "Korttjenesten er utilgjengelig, prøver igjen…".into(),
            (En, Msg::Status(ReaderStatus::ServiceUnavailable(_))) => "Smart card service unavailable, retrying…".into(),

            (Nb, Msg::CopiedTitle(n)) => format!("{n} lest og kopiert til utklippstavlen"),
            (En, Msg::CopiedTitle(n)) => format!("{n} read and copied to clipboard"),
            (Nb, Msg::CopiedBody) => "Lim det inn i registreringsskjemaet.".into(),
            (En, Msg::CopiedBody) => "Paste it into the registration form.".into(),

            (Nb, Msg::ReadFailedTitle) => "Kunne ikke lese kortet".into(),
            (En, Msg::ReadFailedTitle) => "Could not read card".into(),
            (Nb, Msg::ReadError(e)) => match e {
                ReadError::NotTravelCard => "Dette ser ikke ut som et reisekort fra AtB.".into(),
                ReadError::LostContact(_) => "Mistet kontakten med kortet. Hold det i ro og prøv igjen.".into(),
                ReadError::ReadFailed(d) => format!("Kunne ikke lese kortnummeret ({d})."),
                ReadError::DataTooShort => "Kortdataene var kortere enn forventet.".into(),
                ReadError::ConnectFailed(_) => "Kunne ikke koble til kortet. Løft det av og legg det på igjen.".into(),
            },
            (En, Msg::ReadError(e)) => match e {
                ReadError::NotTravelCard => "This doesn't look like an AtB travel card.".into(),
                ReadError::LostContact(_) => "Lost contact with the card. Hold it still and try again.".into(),
                ReadError::ReadFailed(d) => format!("Could not read the card number ({d})."),
                ReadError::DataTooShort => "Card data was shorter than expected.".into(),
                ReadError::ConnectFailed(_) => "Could not connect to the card. Lift it off and put it back.".into(),
            },

            (Nb, Msg::UnexpectedNumberTitle) => "Uventet kortnummer".into(),
            (En, Msg::UnexpectedNumberTitle) => "Unexpected card number".into(),
            (Nb, Msg::UnexpectedSerial(e)) => {
                format!("Serienummeret {} har {} sifre; skjemaet godtar {min}–{max}.", e.serial, e.serial.len())
            }
            (En, Msg::UnexpectedSerial(e)) => {
                format!("Serial {} has {} digits; the form accepts {min}–{max}.", e.serial, e.serial.len())
            }

            (Nb, Msg::CopyFailedTitle) => "Kunne ikke kopiere kortnummeret".into(),
            (En, Msg::CopyFailedTitle) => "Could not copy card number".into(),
            (Nb, Msg::AutostartFailedTitle) => "Kunne ikke endre automatisk oppstart".into(),
            (En, Msg::AutostartFailedTitle) => "Could not change start at login".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norwegian_locales() {
        for l in ["nb", "nb-NO", "nb_NO.UTF-8", "nn-NO", "no", "NB-no"] {
            assert_eq!(lang_from_locale(l), Lang::Nb, "{l}");
        }
    }

    #[test]
    fn other_locales_are_english() {
        for l in ["en-US", "en-NO", "sv-SE", "de", "", "nl-NL"] {
            assert_eq!(lang_from_locale(l), Lang::En, "{l}");
        }
    }

    #[test]
    fn choice_round_trips() {
        for c in [LangChoice::System, LangChoice::Fixed(Lang::Nb), LangChoice::Fixed(Lang::En)] {
            assert_eq!(LangChoice::parse(c.as_str()), Some(c));
        }
        assert_eq!(LangChoice::parse("fr"), None);
    }

    #[test]
    fn copied_message() {
        assert_eq!(Lang::Nb.t(Msg::CopiedTitle("12011737")), "12011737 lest og kopiert til utklippstavlen");
        assert_eq!(Lang::En.t(Msg::CopiedTitle("12011737")), "12011737 read and copied to clipboard");
    }
}
