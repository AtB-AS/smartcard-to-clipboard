// Minimal smart card tool using macOS' built-in CryptoTokenKit.
// Build: ./build.sh   (compiles and ad-hoc signs with the smartcard entitlement)
//
// Usage:
//   ./card [--reader NAME]              interactive: ATR, UID, then raw APDUs
//   ./card [--reader NAME] number       print the travel card number
//   ./card [--reader NAME] dump        read every freely readable DESFire file
//   ./card [--reader NAME] find NUMBER  dump, then search for NUMBER in common encodings
//
// In interactive mode you can also type `dump` or `find NUMBER`.
// DESFire "additional frame" responses (91 AF) are followed up automatically.

import CryptoTokenKit
import Foundation

// MARK: - Helpers

func hex(_ d: Data) -> String {
    d.map { String(format: "%02X", $0) }.joined(separator: " ")
}

func hex(_ b: [UInt8]) -> String { hex(Data(b)) }

func parseHex(_ s: String) -> Data? {
    let clean = s.filter { $0.isHexDigit }
    guard !clean.isEmpty, clean.count % 2 == 0,
          clean.count == s.filter({ !$0.isWhitespace && $0 != ":" }).count else { return nil }
    var out = Data()
    var i = clean.startIndex
    while i < clean.endIndex {
        let j = clean.index(i, offsetBy: 2)
        out.append(UInt8(clean[i..<j], radix: 16)!)
        i = j
    }
    return out
}

func hexdump(_ d: Data, indent: String = "      ") {
    let b = [UInt8](d)
    if b.isEmpty { print(indent + "(empty)"); return }
    for off in stride(from: 0, to: b.count, by: 16) {
        let chunk = b[off..<min(off + 16, b.count)]
        let h = chunk.map { String(format: "%02X", $0) }.joined(separator: " ")
            .padding(toLength: 47, withPad: " ", startingAt: 0)
        let a = String(chunk.map { (0x20...0x7E).contains($0) ? Character(UnicodeScalar($0)) : "." })
        print(indent + String(format: "%04X  ", off) + h + "  " + a)
    }
}

/// Turns a callback-based API into a blocking call.
func blocking<T>(_ body: (@escaping (T) -> Void) -> Void) -> T {
    let sem = DispatchSemaphore(value: 0)
    var result: T?
    body { result = $0; sem.signal() }
    sem.wait()
    return result!
}

func fail(_ msg: String) -> Never {
    FileHandle.standardError.write((msg + "\n").data(using: .utf8)!)
    exit(1)
}

// MARK: - Transport

enum CardError: Error, CustomStringConvertible {
    case transport(String)
    case iso(UInt8, UInt8)
    case desfire(UInt8)

    var description: String {
        switch self {
        case .transport(let msg): return msg
        case .iso(let a, let b): return String(format: "SW %02X %02X", a, b)
        case .desfire(let s):
            let names: [UInt8: String] = [
                0x0C: "no changes", 0x1C: "illegal command", 0x1E: "integrity error",
                0x40: "no such key", 0x7E: "length error", 0x9D: "permission denied",
                0x9E: "parameter error", 0xA0: "application not found",
                0xAE: "authentication required", 0xBE: "boundary error", 0xF0: "file not found",
            ]
            return names[s] ?? String(format: "DESFire status %02X", s)
        }
    }
}

func transmit(_ card: TKSmartCard, _ apdu: Data) throws -> Data {
    let (resp, err): (Data?, Error?) = blocking { done in
        card.transmit(apdu) { done(($0, $1)) }
    }
    if let err { throw CardError.transport(err.localizedDescription) }
    guard let resp, resp.count >= 2 else { throw CardError.transport("short response") }
    return resp
}

/// Sends an APDU and chases DESFire 91 AF frames, returning (data, sw1, sw2).
func send(_ card: TKSmartCard, _ apdu: Data, verbose: Bool = false) throws -> (Data, UInt8, UInt8) {
    var data = Data()
    var resp = try transmit(card, apdu)
    while resp.suffix(2) == Data([0x91, 0xAF]) {
        data += resp.dropLast(2)
        if verbose { print("  <- \(hex(resp))  (more frames, sending 90 AF 00 00 00)") }
        resp = try transmit(card, Data([0x90, 0xAF, 0x00, 0x00, 0x00]))
    }
    data += resp.dropLast(2)
    let sw = resp.suffix(2)
    return (data, sw[sw.startIndex], sw[sw.startIndex + 1])
}

/// DESFire native command wrapped in ISO 7816 (CLA 90).
func desfire(_ card: TKSmartCard, _ cmd: UInt8, _ params: [UInt8] = []) throws -> Data {
    var apdu: [UInt8] = [0x90, cmd, 0x00, 0x00]
    if !params.isEmpty { apdu.append(UInt8(params.count)); apdu += params }
    apdu.append(0x00)
    let (data, sw1, sw2) = try send(card, Data(apdu))
    guard sw1 == 0x91 else { throw CardError.iso(sw1, sw2) }
    guard sw2 == 0x00 else { throw CardError.desfire(sw2) }
    return data
}

// MARK: - Dump

struct Blob {
    let label: String
    let data: Data
}

func le24(_ b: [UInt8], _ i: Int) -> Int {
    guard b.count >= i + 3 else { return 0 }
    return Int(b[i]) | Int(b[i + 1]) << 8 | Int(b[i + 2]) << 16
}

func keyName(_ k: UInt8) -> String {
    switch k {
    case 0xE: return "free"
    case 0xF: return "never"
    default: return "key \(k)"
    }
}

/// Reads everything on a DESFire card that doesn't need a key.
func dumpCard(_ card: TKSmartCard, uid: Data?) -> [Blob] {
    var blobs: [Blob] = []
    if let uid { blobs.append(Blob(label: "UID", data: uid)) }

    do {
        let v = try desfire(card, 0x60)
        print("DESFire GetVersion: \(hex(v))")
    } catch {
        print("GetVersion failed (\(error)). This may not be a DESFire card.")
        return blobs
    }

    do { _ = try desfire(card, 0x5A, [0, 0, 0]) } catch { print("Select PICC: \(error)") }
    let aidBytes: [UInt8]
    do { aidBytes = [UInt8](try desfire(card, 0x6A)) } catch {
        print("GetApplicationIDs: \(error)")
        return blobs
    }
    let aids = stride(from: 0, to: aidBytes.count - 2, by: 3).map { Array(aidBytes[$0..<$0 + 3]) }
    print("Applications: \(aids.isEmpty ? "none" : aids.map { aidName($0) }.joined(separator: ", "))")

    for aid in aids {
        let name = aidName(aid)
        print("\nApplication \(name)")
        do { _ = try desfire(card, 0x5A, aid) } catch { print("  select: \(error)"); continue }

        let fids: [UInt8]
        do { fids = [UInt8](try desfire(card, 0x6F)) } catch { print("  GetFileIDs: \(error)"); continue }
        if fids.isEmpty { print("  (no files)") }

        for fid in fids {
            let fidStr = String(format: "%02X", fid)
            var s: [UInt8] = []
            do { s = [UInt8](try desfire(card, 0xF5, [fid])) } catch {
                print("  File \(fidStr): settings: \(error)")
            }
            let type: UInt8? = s.count >= 4 ? s[0] : nil

            if let type {
                let comm = ["plain", "MAC", "plain?", "encrypted"][Int(s[1] & 0x03)]
                let read = keyName(s[3] >> 4), readWrite = keyName(s[2] >> 4)
                let info: String
                switch type {
                case 0, 1: info = "\(type == 0 ? "standard" : "backup") data, \(le24(s, 4)) bytes"
                case 2: info = "value"
                case 3, 4: info = "\(type == 3 ? "linear" : "cyclic") records, \(le24(s, 10))×\(le24(s, 4)) bytes"
                default: info = "type \(type)"
                }
                print("  File \(fidStr): \(info), comm \(comm), read: \(read), read/write: \(readWrite)")
            }

            do {
                let data: Data
                switch type {
                case 2:
                    data = try desfire(card, 0x6C, [fid])
                    let b = [UInt8](data)
                    if b.count == 4 {
                        let v = Int32(bitPattern: UInt32(b[0]) | UInt32(b[1]) << 8 | UInt32(b[2]) << 16 | UInt32(b[3]) << 24)
                        print("      value: \(v)")
                    }
                case 3, 4:
                    data = try desfire(card, 0xBB, [fid, 0, 0, 0, 0, 0, 0])
                default:
                    data = try desfire(card, 0xBD, [fid, 0, 0, 0, 0, 0, 0])
                }
                hexdump(data)
                blobs.append(Blob(label: "app \(name) file \(fidStr)", data: data))
            } catch {
                print("      read: \(error)")
            }
        }
    }
    return blobs
}

func aidName(_ aid: [UInt8]) -> String {
    // AIDs go over the wire little-endian; show them the conventional way.
    String(format: "%06X", Int(aid[0]) | Int(aid[1]) << 8 | Int(aid[2]) << 16)
}

// MARK: - Card number

func luhnDigit(_ digits: String) -> Int {
    var sum = 0
    for (i, c) in digits.reversed().enumerated() {
        var d = c.wholeNumberValue!
        if i % 2 == 0 { d *= 2; if d > 9 { d -= 9 } }
        sum += d
    }
    return (10 - sum % 10) % 10
}

/// The printed travel card number: "1616" + serial zero-padded to 11 digits + Luhn digit.
/// The serial is a big-endian uint32 at bytes 4–7 of file 0C in application 578000,
/// which is readable without a key.
/// Derived from a single card (1616 0001 20117373 ↔ serial 12011737), so the
/// fixed "1616" prefix and the padding width are inferred, not specified anywhere.
func readCardNumber(_ card: TKSmartCard) throws -> String {
    _ = try desfire(card, 0x5A, [0x00, 0x80, 0x57]) // AID 578000, little-endian
    let b = [UInt8](try desfire(card, 0xBD, [0x0C, 0, 0, 0, 0, 0, 0]))
    guard b.count >= 8 else { throw CardError.transport("file 0C too short (\(b.count) bytes)") }
    let serial = UInt32(b[4]) << 24 | UInt32(b[5]) << 16 | UInt32(b[6]) << 8 | UInt32(b[7])
    let body = "1616" + String(format: "%011u", serial)
    let full = body + String(luhnDigit(body))
    // Group like the print on the card: 4 4 8
    let s = Array(full)
    return "\(String(s[0..<4])) \(String(s[4..<8])) \(String(s[8...]))"
}

// MARK: - Search

func occurrences(_ p: [UInt8], in b: [UInt8]) -> [Int] {
    guard !p.isEmpty, p.count <= b.count else { return [] }
    return (0...(b.count - p.count)).filter { b[$0..<$0 + p.count].elementsEqual(p) }
}

/// Looks for a decimal number as ASCII, BCD (any nibble alignment), and big/little-endian binary.
/// Also tries it without its last digit, since printed card numbers often end in a check digit.
func findNumber(_ digits: String, in blobs: [Blob]) {
    var candidates = [digits]
    if digits.count > 6 { candidates.append(String(digits.dropLast())) }
    var found = false

    for (ci, cand) in candidates.enumerated() {
        let tag = ci == 0 ? "" : "  [without last digit: \(cand)]"
        var patterns: [(String, [UInt8])] = [("ASCII", Array(cand.utf8))]
        if let v = UInt64(cand), v > 0 {
            var be: [UInt8] = []
            var x = v
            while x > 0 { be.insert(UInt8(x & 0xFF), at: 0); x >>= 8 }
            if be.count >= 3 {
                patterns.append(("binary big-endian (\(hex(be)))", be))
                patterns.append(("binary little-endian (\(hex(be.reversed())))", be.reversed()))
            }
        }

        for blob in blobs {
            let bytes = [UInt8](blob.data)
            for (name, p) in patterns {
                for off in occurrences(p, in: bytes) {
                    print("  ✔ \(blob.label), offset \(off): \(name)\(tag)")
                    found = true
                }
            }
            let nibbles = bytes.map { String(format: "%02X", $0) }.joined()
            var range = nibbles.startIndex..<nibbles.endIndex
            while let m = nibbles.range(of: cand, range: range) {
                let n = nibbles.distance(from: nibbles.startIndex, to: m.lowerBound)
                print("  ✔ \(blob.label), offset \(n / 2)\(n % 2 == 1 ? " (high nibble +1)" : ""): BCD\(tag)")
                found = true
                range = m.upperBound..<nibbles.endIndex
            }
        }
    }

    if !found {
        print("  No match in the freely readable data. The number may be in a key-protected file,")
        print("  or stored in an encoding not covered here. Check the hex dumps above.")
    }
}

// MARK: - Main

setvbuf(stdout, nil, _IOLBF, 0)

let usage = "Usage: ./card [--reader NAME] [number | dump | find NUMBER]"
var args = Array(CommandLine.arguments.dropFirst())
var readerFilter: String?
if let i = args.firstIndex(of: "--reader") {
    guard i + 1 < args.count else { fail(usage) }
    readerFilter = args[i + 1]
    args.removeSubrange(i...(i + 1))
}
let action = args.first
let findDigits = args.dropFirst().joined().filter { $0.isNumber }
switch action {
case nil, "dump", "number": break
case "find": if findDigits.isEmpty { fail(usage) }
default: fail(usage)
}

guard let manager = TKSmartCardSlotManager.default else {
    fail("CryptoTokenKit slot manager unavailable. Build with ./build.sh so the binary gets the com.apple.security.smartcard entitlement.")
}

let names = manager.slotNames
guard !names.isEmpty else { fail("No smart card readers found.") }
print("Readers:")
names.forEach { print("  - \($0)") }

let readerName = readerFilter.flatMap { f in names.first { $0.localizedCaseInsensitiveContains(f) } }
    ?? names.first { $0.contains("PICC") }
    ?? names[0]
print("Using: \(readerName)\n")

guard let slot: TKSmartCardSlot = blocking({ done in
    manager.getSlot(withName: readerName) { done($0) }
}) else { fail("Could not open reader \(readerName)") }

while true {
    // Wait for a usable card.
    var announced = false
    while slot.state != .validCard {
        if !announced { print("Waiting for card…"); announced = true }
        if slot.state == .missing { fail("Reader disappeared.") }
        usleep(200_000)
    }

    guard let card = slot.makeSmartCard() else { usleep(200_000); continue }
    let (ok, err): (Bool, Error?) = blocking { done in card.beginSession { done(($0, $1)) } }
    guard ok else { print("beginSession failed: \(err?.localizedDescription ?? "?")"); usleep(500_000); continue }

    print("Card present")
    if let atr = slot.atr { print("  ATR: \(hex(atr.bytes))") }
    var uid: Data?
    if let (data, sw1, sw2) = try? send(card, Data([0xFF, 0xCA, 0x00, 0x00, 0x00])) {
        if sw1 == 0x90 && sw2 == 0x00 {
            uid = data
            print("  UID: \(hex(data))")
        } else {
            print("  UID query returned SW \(String(format: "%02X %02X", sw1, sw2))")
        }
    }
    print()

    switch action {
    case "number":
        do { print(try readCardNumber(card)) } catch { fail("Could not read card number: \(error)") }
        card.endSession(); exit(0)
    case "dump":
        _ = dumpCard(card, uid: uid)
        card.endSession(); exit(0)
    case "find":
        let blobs = dumpCard(card, uid: uid)
        print("\nSearching for \(findDigits):")
        findNumber(findDigits, in: blobs)
        card.endSession(); exit(0)
    default:
        break
    }

    if let number = try? readCardNumber(card) { print("Card number: \(number)\n") }
    print("Type APDUs in hex (e.g. 90 60 00 00 00 for DESFire GetVersion), `dump`, `find NUMBER`, or `q` to quit.")
    var blobs: [Blob]?

    repl: while true {
        print("apdu> ", terminator: "")
        fflush(stdout)
        guard let line = readLine() else { card.endSession(); exit(0) }
        let trimmed = line.trimmingCharacters(in: .whitespaces)
        if trimmed.isEmpty { continue }
        if trimmed == "q" || trimmed == "quit" { card.endSession(); exit(0) }

        if trimmed == "dump" {
            blobs = dumpCard(card, uid: uid)
            continue
        }
        if trimmed.hasPrefix("find") {
            let digits = trimmed.dropFirst(4).filter { $0.isNumber }
            guard !digits.isEmpty else { print("  usage: find NUMBER"); continue }
            if blobs == nil { blobs = dumpCard(card, uid: uid) }
            print("\nSearching for \(digits):")
            findNumber(String(digits), in: blobs!)
            continue
        }

        guard let apdu = parseHex(trimmed) else { print("  not valid hex"); continue }
        do {
            let (data, sw1, sw2) = try send(card, apdu, verbose: true)
            if !data.isEmpty { print("  data: \(hex(data))") }
            print("  SW:   \(String(format: "%02X %02X", sw1, sw2))")
        } catch {
            print("  error: \(error)")
            if !card.isValid || slot.state != .validCard {
                print("Card removed.\n")
                card.endSession()
                break repl
            }
        }
    }
}
