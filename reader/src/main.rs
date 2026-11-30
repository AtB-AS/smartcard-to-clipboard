//! Tray app: scan an AtB travel card, get its number on the clipboard.
//!
//! `reisekort-til-utklippstavle --once` waits for one card, prints the numbers
//! and exits (handy for testing without the tray UI).

// No console window for release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod card;
mod i18n;

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use auto_launch::{AutoLaunch, AutoLaunchBuilder, MacOSLaunchMode};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use card::ReaderStatus;
use i18n::{Lang, LangChoice, Msg};

const APP_NAME: &str = "Reisekort til utklippstavle";
/// Same as `identifier` in Cargo.toml; the installers put it on the shortcuts.
#[cfg(windows)]
const APP_ID: &str = "no.atb.reisekort-til-utklippstavle";

enum UserEvent {
    Card(card::Event),
    Menu(MenuEvent),
}

fn main() {
    if std::env::args().any(|a| a == "--once") {
        run_once();
    }

    #[cfg(target_os = "macos")]
    set_notification_identity();
    #[cfg(windows)]
    register_notification_identity();

    #[allow(unused_mut)]
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        // Menu bar only, no Dock icon.
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }

    let menu_proxy = Mutex::new(event_loop.create_proxy());
    MenuEvent::set_event_handler(Some(Arc::new(move |e| {
        let _ = menu_proxy.lock().unwrap().send_event(UserEvent::Menu(e));
    })));

    let card_proxy = event_loop.create_proxy();
    std::thread::spawn(move || {
        card::watch(|ev| card_proxy.send_event(UserEvent::Card(ev)).is_ok());
    });

    let mut settings = Settings::load();
    let autostart = autostart();
    if let Some(a) = &autostart {
        enable_autostart_on_first_run(a);
    }
    let (ui, menu) = Ui::new(&settings, &autostart);

    let mut status: Option<ReaderStatus> = None;
    let mut last_copied: Option<String> = None;
    ui.apply(&settings, status.as_ref(), last_copied.as_deref());

    let mut tray: Option<TrayIcon> = None;
    let mut clipboard: Option<arboard::Clipboard> = None;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let lang = settings.language.resolve();
        match event {
            // The tray icon must be created once the event loop is running (macOS).
            Event::NewEvents(StartCause::Init) => {
                let builder = TrayIconBuilder::new().with_menu(Box::new(menu.clone())).with_tooltip(APP_NAME);
                #[cfg(target_os = "macos")]
                let builder = builder.with_icon_templated(make_icon());
                #[cfg(not(target_os = "macos"))]
                let builder = builder.with_icon(make_icon());
                tray = Some(builder.build().expect("create tray icon"));
            }

            Event::UserEvent(UserEvent::Menu(e)) => {
                if e.id == *ui.quit.id() {
                    tray.take();
                    *control_flow = ControlFlow::Exit;
                } else if e.id == *ui.full.id() {
                    settings.copy_full = ui.full.is_checked();
                    settings.save();
                } else if e.id == *ui.autostart.id() {
                    // The check mark has already flipped; it shows the wanted state.
                    let want = ui.autostart.is_checked();
                    if let Some(a) = &autostart {
                        let result = if want { a.enable() } else { a.disable() };
                        if let Err(err) = result {
                            log(&format!("Could not change autostart: {err}"));
                            ui.autostart.set_checked(!want);
                            notify(&lang.t(Msg::AutostartFailedTitle), &err.to_string());
                        }
                    }
                } else if let Some(choice) = ui.language_choice(&e) {
                    settings.language = choice;
                    settings.save();
                    ui.apply(&settings, status.as_ref(), last_copied.as_deref());
                    if let (Some(tray), Some(n)) = (&tray, &last_copied) {
                        let _ = tray.set_tooltip(Some(choice.resolve().t(Msg::TooltipLastCopied(n))));
                    }
                }
            }

            Event::UserEvent(UserEvent::Card(ev)) => match ev {
                card::Event::Status(s) => {
                    if let ReaderStatus::ServiceUnavailable(detail) = &s {
                        log(&format!("Smart card service unavailable: {detail}"));
                    }
                    ui.status.set_text(lang.t(Msg::Status(&s)));
                    status = Some(s);
                }
                card::Event::Error(e) => {
                    log(&format!("Card error: {e:?}"));
                    notify(&lang.t(Msg::ReadFailedTitle), &lang.t(Msg::ReadError(&e)));
                }
                card::Event::Read { serial } => match card::text_to_copy(serial, settings.copy_full) {
                    Err(e) => notify(&lang.t(Msg::UnexpectedNumberTitle), &lang.t(Msg::UnexpectedSerial(&e))),
                    Ok(text) => match copy_to_clipboard(&mut clipboard, &text) {
                        Ok(()) => {
                            ui.last.set_text(lang.t(Msg::LastCopied(&text)));
                            if let Some(tray) = &tray {
                                let _ = tray.set_tooltip(Some(lang.t(Msg::TooltipLastCopied(&text))));
                            }
                            notify(&lang.t(Msg::CopiedTitle(&text)), &lang.t(Msg::CopiedBody));
                            last_copied = Some(text);
                        }
                        Err(e) => {
                            log(&format!("Clipboard error: {e}"));
                            notify(&lang.t(Msg::CopyFailedTitle), &e);
                        }
                    },
                },
            },
            _ => {}
        }
    });
}

// MARK: - Menu

struct Ui {
    status: MenuItem,
    last: MenuItem,
    full: CheckMenuItem,
    autostart: CheckMenuItem,
    lang_system: CheckMenuItem,
    lang_nb: CheckMenuItem,
    lang_en: CheckMenuItem,
    quit: MenuItem,
}

impl Ui {
    /// Builds the menu. Texts are filled in by [`Ui::apply`].
    fn new(settings: &Settings, autostart: &Option<AutoLaunch>) -> (Self, Menu) {
        let ui = Ui {
            status: MenuItem::new("", false, None),
            last: MenuItem::new("", false, None),
            full: CheckMenuItem::new("", true, settings.copy_full, None),
            autostart: CheckMenuItem::new(
                "",
                autostart.is_some(),
                autostart.as_ref().is_some_and(|a| a.is_enabled().unwrap_or(false)),
                None,
            ),
            lang_system: CheckMenuItem::new("", true, false, None),
            lang_nb: CheckMenuItem::new(i18n::NORWEGIAN, true, false, None),
            lang_en: CheckMenuItem::new(i18n::ENGLISH, true, false, None),
            quit: MenuItem::new("", true, None),
        };
        let language = Submenu::with_items(
            i18n::LANGUAGE_MENU,
            true,
            &[&ui.lang_system, &PredefinedMenuItem::separator(), &ui.lang_nb, &ui.lang_en],
        )
        .expect("build language menu");
        let menu = Menu::new();
        menu.append_items(&[
            &ui.status,
            &ui.last,
            &PredefinedMenuItem::separator(),
            &ui.full,
            &ui.autostart,
            &language,
            &PredefinedMenuItem::separator(),
            &ui.quit,
        ])
        .expect("build menu");
        (ui, menu)
    }

    /// Sets every text in the current language, and the language check marks.
    fn apply(&self, settings: &Settings, status: Option<&ReaderStatus>, last: Option<&str>) {
        let lang = settings.language.resolve();
        self.status.set_text(status.map_or_else(|| lang.t(Msg::Starting), |s| lang.t(Msg::Status(s))));
        self.last.set_text(last.map_or_else(|| lang.t(Msg::NothingCopied), |n| lang.t(Msg::LastCopied(n))));
        self.full.set_text(lang.t(Msg::CopyFull));
        self.autostart.set_text(lang.t(Msg::StartAtLogin));
        self.lang_system.set_text(lang.t(Msg::SystemLanguage));
        self.quit.set_text(lang.t(Msg::Quit));
        // Acts like radio buttons: set all three, since clicking toggles the clicked one.
        self.lang_system.set_checked(settings.language == LangChoice::System);
        self.lang_nb.set_checked(settings.language == LangChoice::Fixed(Lang::Nb));
        self.lang_en.set_checked(settings.language == LangChoice::Fixed(Lang::En));
    }

    fn language_choice(&self, e: &MenuEvent) -> Option<LangChoice> {
        if e.id == *self.lang_system.id() {
            Some(LangChoice::System)
        } else if e.id == *self.lang_nb.id() {
            Some(LangChoice::Fixed(Lang::Nb))
        } else if e.id == *self.lang_en.id() {
            Some(LangChoice::Fixed(Lang::En))
        } else {
            None
        }
    }
}

// MARK: - Settings and files

/// Per-user folder for settings, the log, the autostart marker and the toast icon.
fn data_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("reisekort-til-utklippstavle"))
}

/// Saved as `key=value` lines in `settings` in the data dir.
struct Settings {
    language: LangChoice,
    copy_full: bool,
}

impl Settings {
    fn path() -> Option<PathBuf> {
        data_dir().map(|d| d.join("settings"))
    }

    fn load() -> Self {
        let mut settings = Settings { language: LangChoice::System, copy_full: false };
        let text = Self::path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        for line in text.lines() {
            match line.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
                Some(("language", v)) => {
                    if let Some(choice) = LangChoice::parse(v) {
                        settings.language = choice;
                    }
                }
                Some(("copy_full", v)) => settings.copy_full = v == "true",
                _ => {}
            }
        }
        settings
    }

    fn save(&self) {
        let Some(path) = Self::path() else { return };
        let text = format!("language={}\ncopy_full={}\n", self.language.as_str(), self.copy_full);
        let result = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, text));
        if let Err(e) = result {
            log(&format!("Could not save settings: {e}"));
        }
    }
}

/// Appends a line to card-reader.log in the data dir. Release builds on
/// Windows have no console, so this is where problems show up.
fn log(msg: &str) {
    eprintln!("{msg}");
    let Some(dir) = data_dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("card-reader.log")) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{secs}] {msg}");
    }
}

// MARK: - Start at login

fn autostart() -> Option<AutoLaunch> {
    let exe = std::env::current_exe().ok()?;
    AutoLaunchBuilder::new()
        .set_app_name(APP_NAME)
        .set_app_path(exe.to_str()?)
        .set_macos_launch_mode(MacOSLaunchMode::LaunchAgent)
        .build()
        .ok()
}

/// Turns on start-at-login the first time a release build runs, so people
/// never have to think about it. Later runs respect whatever the user chose.
/// Debug builds never register themselves.
fn enable_autostart_on_first_run(autostart: &AutoLaunch) {
    if cfg!(debug_assertions) {
        return;
    }
    let Some(dir) = data_dir() else { return };
    let marker = dir.join("autostart-configured");
    if marker.exists() {
        return;
    }
    if autostart.enable().is_ok() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&marker, "");
    }
}

// MARK: - Command line

fn run_once() -> ! {
    let lang = i18n::system_lang();
    let mut code = 1;
    card::watch(|ev| match ev {
        card::Event::Status(s) => {
            eprintln!("{}", lang.t(Msg::Status(&s)));
            true
        }
        card::Event::Read { serial } => {
            println!("serial: {serial}");
            println!("full:   {}", card::group(&card::full_number(serial)));
            code = 0;
            false
        }
        card::Event::Error(e) => {
            eprintln!("error: {} ({e:?})", lang.t(Msg::ReadError(&e)));
            false
        }
    });
    std::process::exit(code);
}

// MARK: - Clipboard and notifications

fn copy_to_clipboard(clipboard: &mut Option<arboard::Clipboard>, text: &str) -> Result<(), String> {
    if clipboard.is_none() {
        *clipboard = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
    }
    clipboard.as_mut().unwrap().set_text(text).map_err(|e| e.to_string())
}

/// macOS toasts are posted on behalf of an app bundle. Without this,
/// notify-rust asks the system for an app named "use_default", which pops up
/// a "Choose Application" dialog. Inside a packaged .app we use its own
/// bundle id; when running a bare binary (development) we post as Terminal.
#[cfg(target_os = "macos")]
fn set_notification_identity() {
    let bundle_id = std::env::current_exe()
        .ok()
        .and_then(|exe| {
            // …/Name.app/Contents/MacOS/binary → …/Name.app/Contents/Info.plist
            let contents = exe.parent()?.parent()?;
            if !contents.ends_with("Contents") {
                return None;
            }
            let plist = std::fs::read_to_string(contents.join("Info.plist")).ok()?;
            let after_key = plist.split("<key>CFBundleIdentifier</key>").nth(1)?;
            let value = after_key.split("<string>").nth(1)?.split("</string>").next()?;
            Some(value.trim().to_owned())
        })
        .unwrap_or_else(|| "com.apple.Terminal".to_owned());
    let _ = notify_rust::set_application(&bundle_id);
}

/// Windows only shows toasts from an app identity (AppUserModelID) it knows.
/// notify-rust otherwise borrows PowerShell's, which many machines silently
/// drop. Registering our own under HKCU works without admin rights and
/// without depending on how the app was installed.
#[cfg(windows)]
fn register_notification_identity() {
    let result = (|| -> Result<(), String> {
        let key = windows_registry::CURRENT_USER
            .create(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))
            .map_err(|e| e.to_string())?;
        key.set_string("DisplayName", APP_NAME).map_err(|e| e.to_string())?;
        if let Some(dir) = data_dir() {
            let icon = dir.join("toast-icon.png");
            if std::fs::create_dir_all(&dir).is_ok()
                && std::fs::write(&icon, include_bytes!("../icons/icon-256.png")).is_ok()
            {
                key.set_string("IconUri", icon.to_string_lossy()).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        log(&format!("Could not register notification identity: {e}"));
    }
}

/// Shown off the main thread so a slow notification service never blocks the UI.
fn notify(summary: &str, body: &str) {
    let (summary, body) = (summary.to_owned(), body.to_owned());
    std::thread::spawn(move || {
        let mut n = notify_rust::Notification::new();
        n.summary(&summary).body(&body);
        #[cfg(windows)]
        n.app_id(APP_ID);
        if let Err(e) = n.show() {
            log(&format!("Notification failed ({summary}): {e}"));
        }
    });
}

/// A small card-with-stripe glyph. Black + template on macOS so it follows the
/// menu bar's light/dark appearance; a mid-tone color elsewhere.
fn make_icon() -> Icon {
    const S: i32 = 32;
    let rgb: [u8; 3] = if cfg!(target_os = "macos") { [0, 0, 0] } else { [0x1F, 0x8A, 0x70] };
    let in_card = |x: i32, y: i32| {
        let (x0, y0, x1, y1, r) = (2, 7, 29, 24, 3);
        if x < x0 || x > x1 || y < y0 || y > y1 {
            return false;
        }
        let (cx, cy) = (x.clamp(x0 + r, x1 - r), y.clamp(y0 + r, y1 - r));
        (x - cx).pow(2) + (y - cy).pow(2) <= r * r
    };
    let mut px = Vec::with_capacity((S * S * 4) as usize);
    for y in 0..S {
        for x in 0..S {
            let on = in_card(x, y) && !(11..=14).contains(&y);
            px.extend_from_slice(&rgb);
            px.push(if on { 255 } else { 0 });
        }
    }
    Icon::from_rgba(px, S as u32, S as u32).expect("valid icon")
}
