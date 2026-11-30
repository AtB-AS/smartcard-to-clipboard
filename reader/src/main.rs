//! Tray app: scan an AtB travel card, get its number on the clipboard.
//!
//! `card-reader --once` waits for one card, prints the numbers and exits
//! (handy for testing without the tray UI).

// No console window for release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod card;

use std::sync::{Arc, Mutex};

use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use auto_launch::{AutoLaunch, AutoLaunchBuilder, MacOSLaunchMode};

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

    let status_item = MenuItem::new("Starting…", false, None);
    let last_item = MenuItem::new("Nothing copied yet", false, None);
    let full_item = CheckMenuItem::new("Copy full 16-digit number instead of serial", true, false, None);
    let autostart = autostart();
    if let Some(a) = &autostart {
        enable_autostart_on_first_run(a);
    }
    let autostart_item = CheckMenuItem::new(
        "Start automatically at login",
        autostart.is_some(),
        autostart.as_ref().is_some_and(|a| a.is_enabled().unwrap_or(false)),
        None,
    );
    let quit_item = MenuItem::new("Quit", true, None);
    let menu = Menu::new();
    menu.append_items(&[
        &status_item,
        &last_item,
        &PredefinedMenuItem::separator(),
        &full_item,
        &autostart_item,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ])
    .expect("build menu");

    let mut tray: Option<TrayIcon> = None;
    let mut clipboard: Option<arboard::Clipboard> = None;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            // The tray icon must be created once the event loop is running (macOS).
            Event::NewEvents(StartCause::Init) => {
                let builder = TrayIconBuilder::new()
                    .with_menu(Box::new(menu.clone()))
                    .with_tooltip("AtB card reader");
                #[cfg(target_os = "macos")]
                let builder = builder.with_icon_templated(make_icon());
                #[cfg(not(target_os = "macos"))]
                let builder = builder.with_icon(make_icon());
                tray = Some(builder.build().expect("create tray icon"));
            }
            Event::UserEvent(UserEvent::Menu(e)) if e.id == *quit_item.id() => {
                tray.take();
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::Menu(e)) if e.id == *autostart_item.id() => {
                // The check mark has already flipped; it shows the wanted state.
                let want = autostart_item.is_checked();
                if let Some(a) = &autostart {
                    let result = if want { a.enable() } else { a.disable() };
                    if let Err(err) = result {
                        autostart_item.set_checked(!want);
                        notify("Could not change start-at-login", &err.to_string());
                    }
                }
            }
            Event::UserEvent(UserEvent::Card(ev)) => match ev {
                card::Event::Status(s) => status_item.set_text(s),
                card::Event::Error(msg) => notify("Could not read card", &msg),
                card::Event::Read { serial } => match card::text_to_copy(serial, full_item.is_checked()) {
                    Err(msg) => notify("Unexpected card number", &msg),
                    Ok(text) => match copy_to_clipboard(&mut clipboard, &text) {
                        Ok(()) => {
                            last_item.set_text(format!("Last copied: {text}"));
                            if let Some(tray) = &tray {
                                let _ = tray.set_tooltip(Some(format!("AtB card reader — last copied {text}")));
                            }
                            notify(&format!("{text} read and copied to clipboard"), "Paste it into the registration form.");
                        }
                        Err(e) => notify("Could not copy card number", &e),
                    },
                },
            },
            _ => {}
        }
    });
}

const APP_NAME: &str = "AtB Card Reader";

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
    let Some(dir) = dirs::config_dir().map(|d| d.join("atb-card-reader")) else { return };
    let marker = dir.join("autostart-configured");
    if marker.exists() {
        return;
    }
    if autostart.enable().is_ok() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&marker, "");
    }
}

fn run_once() -> ! {
    let mut code = 1;
    card::watch(|ev| match ev {
        card::Event::Status(s) => {
            eprintln!("{s}");
            true
        }
        card::Event::Read { serial } => {
            println!("serial: {serial}");
            println!("full:   {}", card::group(&card::full_number(serial)));
            code = 0;
            false
        }
        card::Event::Error(e) => {
            eprintln!("error: {e}");
            false
        }
    });
    std::process::exit(code);
}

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

/// Shown off the main thread so a slow notification service never blocks the UI.
fn notify(summary: &str, body: &str) {
    let (summary, body) = (summary.to_owned(), body.to_owned());
    std::thread::spawn(move || {
        let _ = notify_rust::Notification::new().summary(&summary).body(&body).show();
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
