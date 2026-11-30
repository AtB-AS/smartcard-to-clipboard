# Reisekort til utklippstavle

A small app that reads the number of an AtB travel card and copies it to the
clipboard, so you can paste it into the card registration page instead of
typing it in.

## What it does

1. You put a travel card on the card reader.
2. The app reads the card number.
3. A message pops up: **"12011737 read and copied to clipboard"**.
4. You click in the card number field on the registration page and paste
   (**⌘V** on Mac, **Ctrl+V** on Windows).

That's it. There is no window to open and nothing to click in the app.

## Which card reader to buy

You need a USB card reader that reads cards **without contact (NFC)**. The
safe choice is the one the app was tested with:

- **ACS ACR1252U** (the newer **ACR1552U** should work too)

Other readers work if the product description says **contactless / NFC**,
**PC/SC** and **CCID** (sometimes written "driverless" or "plug and play").
If you're buying many readers of a different model, test one with a travel card
first.

These will **not** work:

| Reader | Why not |
|---|---|
| Readers with a slot you push a card into (for ID cards or BankID) | The travel card has to be held against the reader, not pushed into it. |
| Cheap "USB RFID readers" that type the number like a keyboard | They don't let the app read the card. |
| Readers for 125 kHz access badges | Wrong kind of card. |
| ACS ACR122U | An older model that is unreliable on newer Macs and on Linux. |

You don't need to install any software from the reader's manufacturer.

## Installing

Download the installer for your computer from the
[latest release](../../releases/latest):

| Computer | File to download |
|---|---|
| Mac | `Reisekort-til-utklippstavle-…-macOS.dmg` |
| Windows | `Reisekort-til-utklippstavle-…-Windows-setup.exe` |

- **Mac:** open the `.dmg` and drag **Reisekort til utklippstavle** into **Applications**.
  Then open it once from Applications.
- **Windows:** run the `-setup.exe` and follow the steps. You don't need to be
  an administrator.

The first time it runs, the app sets itself to start automatically whenever
you log in, so you never need to remember to open it again.

If your school's IT department installs software for you, point them at the
Windows `.msi` file, which is made for installing on many PCs at once.

## Using it

- Plug in the card reader, then put a card on it. You'll see a notification
  with the number, and the number is on your clipboard, ready to paste.
- To read another card, take the first one off and put the next one on.
- The app lives in the **menu bar** at the top of the screen (Mac) or the
  **system tray** at the bottom right (Windows), as a small card icon.
  Click it to see the last number copied, change settings or quit.

### If something doesn't work

| What you see | What to do |
|---|---|
| No notification when you put the card on | Check the card icon is in the menu bar or system tray. If not, open Reisekort til utklippstavle again. Check that the reader is plugged in. |
| "This doesn't look like an AtB travel card" | The card isn't an AtB travel card, or it's a type the app doesn't know. |
| "Lost contact with the card" | The card moved while being read. Lift it off, put it back and hold it still. |
| The number is copied but no notification shows | Notifications may be turned off for **Reisekort til utklippstavle** in system settings, or Focus/Do Not Disturb is on. The number is still on the clipboard. |

If you need help, the app writes problems to a log file that you can send to
support:

- **Mac:** `~/Library/Application Support/reisekort-til-utklippstavle/card-reader.log`
- **Windows:** `%APPDATA%\reisekort-til-utklippstavle\card-reader.log`

## Menu options

Click the card icon to get:

- **Copy full card number (16 digits)**: by default the app copies the card's
  serial number (8 or 9 digits, e.g. `12011737`). Tick this to copy the full
  number printed on the card instead (e.g. `1616000120117373`).
- **Start automatically at login**: on by default. Untick to stop the app
  starting when you log in.
- **Språk / Language**: the app speaks Norwegian (bokmål) or English. By
  default it follows your computer's language: Norwegian if the computer is set
  to Norwegian (bokmål or nynorsk), English otherwise. Pick **Norsk** or
  **English** to override that.
- **Quit**

Your choices are remembered when the app restarts.

---

## Technical description

### How the number is read

AtB travel cards are MIFARE DESFire cards. They hold two applications:

| Application | Contents | Access |
|---|---|---|
| `578000` | File `0C`: 16 bytes of card identification | **Readable without any key** |
| `578001` | Tickets, balance, travel history | Every file needs a key |

The app only uses the public file. Bytes 4–7 of file `0C` are the card serial
as a big-endian 32-bit integer:

```
90 80 00 02 | 00 B7 48 D9 | B6 9C 00 28 00 02 80 40
              └─ 0x00B748D9 = 12011737
```

The number printed on the card is built from the serial:

```
1616 + serial zero-padded to 11 digits + Luhn check digit
1616   00012011737                        3              →  1616 0001 20117373
```

The app sends three commands over PC/SC:

1. Select application `578000`: `90 5A 00 00 03 00 80 57 00`
2. Read file `0C`: `90 BD 00 00 07 0C 00 00 00 00 00 00 00`
3. Take bytes 4–7 of the response

Because the file is public, the app contains no keys or secrets, and it cannot
read or change tickets or balance.

> **Caveat:** this layout was worked out by reading cards, not from a
> specification. It has been checked against the printed number on three
> cards, made in 2018 and 2022. The unit tests in `reader/src/card.rs` pin down the known
> examples.

The registration form accepts 8- and 9-digit serials. The app refuses to copy
a serial of any other length and shows a warning instead. A u32 serial can be
up to 10 digits; current serials are around 600 million.

### Card readers

The app talks to readers only through PC/SC and doesn't depend on any
particular model. A reader works if it:

- reads **ISO 14443 contactless cards at 13.56 MHz** (the card is a MIFARE
  DESFire), and passes APDUs through to the card, as every PC/SC contactless
  reader does;
- is a **USB CCID** device, so the CCID drivers built into macOS, Windows
  ("Microsoft Usbccid Smartcard Reader") and Linux (pcsc-lite's `libccid`)
  handle it without vendor software.

| Reader | Status |
|---|---|
| ACS ACR1252U | Tested (development reader) |
| ACS ACR1552U, Identiv uTrust 3700 F, HID OMNIKEY 5022 CL | Should work (CCID, contactless); untested |
| ACS ACR122U | Avoid: not fully CCID-compliant, unreliable on recent macOS, and on Linux the kernel `pn533` NFC driver grabs it unless blacklisted |
| Contact-only, 125 kHz, or keyboard-emulating ("HID keyboard wedge") readers | Won't work: they can't present a DESFire card to PC/SC |

The app watches every connected reader, so dual-interface readers (contact
slot + contactless) and laptops with a built-in contact slot are fine. The
contact slot just never sees a card.

### Repository layout

```
reader/                  The app (Rust)
  src/card.rs            Card reading, number formats, reader watching, tests
  src/i18n.rs            All user-facing text, in Norwegian and English
  src/main.rs            Tray icon, menu, settings, clipboard, notifications, autostart
  icons/                 App icons for the installers
  Cargo.toml             Dependencies and installer settings
.github/workflows/
  release.yml            Builds installers when a release is published
card.swift, build.sh     Early macOS-only prototype for exploring cards (see below)
```

### How the app works

- **Card access:** [`pcsc`](https://crates.io/crates/pcsc), which wraps the
  operating system's PC/SC API (`PCSC.framework` on macOS, WinSCard on
  Windows, pcsc-lite on Linux). A background thread polls the reader list once
  a second, so readers can be plugged in at any time, and reacts to each card
  insertion. If the smart card service disappears, it reconnects to it (Windows
  stops that service when the last reader is unplugged).
- **Tray and menu:** [`tray-icon`](https://crates.io/crates/tray-icon) on a
  [`tao`](https://crates.io/crates/tao) event loop. On macOS the app has no
  Dock icon (`LSUIElement`).
- **Clipboard:** [`arboard`](https://crates.io/crates/arboard).
- **Notifications:** [`notify-rust`](https://crates.io/crates/notify-rust). On
  macOS the notification is posted as the app bundle's identifier; a bare
  development binary posts as Terminal. On Windows the app registers its own
  identity (`no.atb.reisekort-til-utklippstavle`) under
  `HKCU\Software\Classes\AppUserModelId` at startup and posts toasts with it.
  Without that, toasts borrow PowerShell's identity and are often silently
  dropped. Failed notifications are written to the log file.
- **Language:** [`sys-locale`](https://crates.io/crates/sys-locale) reads the
  OS language; any `nb`, `nn` or `no` locale gives Norwegian (bokmål), anything
  else English. All user-facing text lives in `src/i18n.rs`; `card.rs` reports
  statuses and errors as types, not text. Log messages stay in English.
- **Settings:** language and "copy full number" are saved as `key=value` lines
  in `settings` in the app's data folder (`~/Library/Application Support/reisekort-til-utklippstavle/`
  on Mac, `%APPDATA%\reisekort-til-utklippstavle\` on Windows), next to the log.
- **Start at login:** [`auto-launch`](https://crates.io/crates/auto-launch)
  (a LaunchAgent on macOS, the registry `Run` key on Windows). It's switched on
  the first time a release build runs; a marker file in the user's config
  directory records that, so turning it off sticks. Debug builds never
  register themselves.

### Development

Requires Rust (stable). On Linux you also need
`libpcsclite-dev libgtk-3-dev libxdo-dev libayatana-appindicator3-dev`.

```sh
cd reader
cargo test                       # unit tests (no reader needed)
cargo run                        # run the tray app
cargo run -- --once              # wait for one card, print serial + full number, exit
```

Building installers locally uses
[`cargo-packager`](https://github.com/crabnebula-dev/cargo-packager):

```sh
cargo install cargo-packager --locked
cargo build --release
cargo packager --release --formats dmg --out-dir dist      # macOS
cargo packager --release --formats nsis,wix --out-dir dist # Windows
cargo packager --release --formats deb,appimage --out-dir dist # Linux
```

Don't open a locally built release app from `dist/` unless you mean to: on
first run it registers itself to start at login from that location. Untick
**Start automatically at login** in its menu to undo that.

### Releasing

1. Create a GitHub release with a tag like `v1.2.3` (numbers only; the Windows
   MSI doesn't accept versions like `1.2.3-beta`).
2. Publishing it starts `.github/workflows/release.yml`, which builds on macOS,
   Windows and Linux in parallel and attaches the installers to the release.
   The tag sets the app version, so don't change `Cargo.toml` by hand.

To rebuild installers for an existing release, run the workflow manually from
the Actions tab and enter the tag.

| Output | Built on |
|---|---|
| Universal (Apple Silicon + Intel) `.dmg` | `macos-latest`, using `lipo` |
| NSIS `-setup.exe` (per user, no admin) and WiX `.msi` | `windows-latest` |
| `.deb` and `.AppImage` | `ubuntu-22.04` (older glibc for wider compatibility) |

### Code signing

Unsigned builds are fine for testing but **not for handing out**:

- **macOS** refuses to open an unsigned app downloaded from the internet.
  Signing needs an Apple Developer ID certificate plus notarization. Add these
  repository secrets and the workflow signs and notarizes automatically:
  `APPLE_SIGNING_IDENTITY`, `APPLE_CERTIFICATE` (base64 of the `.p12`),
  `APPLE_CERTIFICATE_PASSWORD`, `APPLE_ID`, `APPLE_PASSWORD` (an app-specific
  password), `APPLE_TEAM_ID`.
- **Windows** shows a SmartScreen warning for unsigned installers. Windows
  signing isn't set up yet (Azure Trusted Signing is one option).

### The Swift prototype

`card.swift` is the macOS-only tool used to work out where the number is
stored. It uses CryptoTokenKit, which only gives the reader to binaries
signed with the `com.apple.security.smartcard` entitlement, so build it with
`./build.sh` rather than running it with `swift card.swift`.

```sh
./build.sh
./card            # interactive: ATR, UID, card number, then raw APDUs
./card number     # print the full card number
./card dump       # print every file that can be read without a key
./card find 1616000120117373   # search the readable data for a number
```

It's kept for exploring new card types; the app doesn't depend on it.

### Status

| | |
|---|---|
| Reading cards, clipboard, notifications on macOS | Tested with real cards |
| Installers built by the release workflow | Not run yet |
| Windows | Card reading and clipboard tested; notifications fixed but not yet retested |
| Linux | Not tested |
| Code signing | Not set up |
