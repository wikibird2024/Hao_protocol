# HaoLink Specification — Part 0: Overview

| Document | HLS-0 Overview |
|---|---|
| Protocol version | 1 |
| Document version | 0.6 (draft) |
| Date | 2026-11-28 |
| Author | Hao Tran |
| Status | 🟡 Draft. Becomes 1.0 when frozen |

## 1. Purpose and scope

HaoLink (Hao Link Protocol, HLP) is a small binary protocol for messages between a host (a PC tool) and one or more devices
(microcontroller boards), or between boards. It runs over any link that carries bytes: UART, RS-485,
USB, TCP, UDP or MQTT.

HaoLink fixes four problems that are common in simple in-house frame formats:

| Problem | HaoLink answer |
|---|---|
| Weak checksums let damaged frames through | CRC-32 over every frame (Part 1 §7) |
| A retried command runs twice | Transaction id + reply cache (Part 1 §9.4) |
| A board keeps moving when the PC dies | Heartbeat watchdog → safe state (Part 2 §5.3) |
| Every new field breaks old tools | Growth rules (Part 3) |

## 2. Document set

| Part | File | Content | Kind |
|---|---|---|---|
| 0 | `overview.md` | Purpose, terms, how it works, conformance, security | normative §3, §4, §8; the rest informative |
| 1 | `frame.md` | Frame layout, integrity, receiving, exchange rules, transports | normative |
| 2 | `core-messages.md` | Message ids, data types, the core messages | normative |
| 3 | `evolution.md` | How messages and the frame may change | normative |
| 4 | `schema-format.md` | The TOML schema: the single source of ids, fields and codes | normative |
| — | `../schema/core.toml` | The core schema (Part 4); Part 2 tables are generated from it | normative |
| A | `open-issues.md` | Proposed changes not yet decided | informative |
| B | `../docs/decisions.md` | Why each choice was made | informative |

"Normative" text is a requirement. "Informative" text explains it and adds no requirement.

## 3. Conventions

- The key words **MUST**, **MUST NOT**, **SHOULD**, **SHOULD NOT** and **MAY** are used as described in
  RFC 2119 and RFC 8174, and only when written in capitals.
- Numbers written `0x..` are hexadecimal. Bytes on the wire are written as hex pairs: `A5 5A`.
- All multi-byte numbers are **little-endian** (least significant byte first).
- Bit 0 is the least significant bit of a byte.
- Sizes are in bytes unless stated otherwise.
- "§n" refers to a section in the same part; "Part n §m" to a section of another part.

## 4. Terms

| Term | Meaning |
|---|---|
| Host | The side that starts requests: a PC tool, a phone app, or a board in charge of others. Address `0x00`, or `0xE0`-`0xFE` on a shared link |
| Device | A board that answers requests and sends events. Address `0x01`-`0xDF` |
| Link | One way into a device: a UART, a USB port, one BLE or TCP connection, one MQTT session |
| Host slot | What a device keeps for one host (link + address): its watchdog and reply cache |
| Frame | One complete unit on the wire: header + payload + CRC |
| Header | The first 16 bytes of a frame |
| Payload | The message data between the header and the CRC |
| Message | The meaning of a frame, named by its `msg_id` |
| Request | A frame that asks a device to do something (kind 0) |
| Response | A device's answer to one request (kind 1) |
| Event | A frame a device sends without being asked (kind 2) |
| txn | Transaction id: links a response to its request; in events, the event counter |
| Reply cache | The device's copy of its last response per host slot, used to answer retries |
| Safe state | The state `StopAll` produces: motion stopped, outputs off |
| Write-only parameter | A setting that can be set but never read back, for secrets (Part 2 §6.4) |
| Schema | The TOML file listing the messages, fields and codes a firmware was built with (Part 4) |

## 5. How it works (informative)

Every frame is like a letter in a standard envelope:

```
┌──────────────────────────────────────────────────┐
│ ★ START MARK           "a frame begins here"     │  magic  A5 5A
│ TO: device 1        FROM: host                   │  dst, src
│ No. 5               SUBJECT: "Start motor"       │  txn, msg_id
│ TYPE: request       RESULT: —                    │  flags (kind), status
├──────────────────────────────────────────────────┤
│ CONTENT: speed = 4000                            │  payload
├──────────────────────────────────────────────────┤
│ 🔒 SEAL: detects damage on the way               │  CRC-32
└──────────────────────────────────────────────────┘
```

| Envelope part | Field | Plain meaning |
|---|---|---|
| Start mark | magic | "A new frame starts here" |
| To / From | dst / src | Who receives it, who sent it |
| Number | txn | Lets the answer say "this answers No. 5" |
| Subject | msg_id | What it's about: Ping, StopAll, a project command… |
| Type | kind | Request (asks), Response (answers), Event (reports on its own) |
| Result | status | In responses: ok, busy, not allowed… |
| Content | payload | The details |
| Seal | CRC-32 | A check number; a damaged frame is thrown away |

## 6. Typical exchanges (informative)

### 6.1 Request and response
```
host                          device
 │── Ping "hi"   No. 1 ─────────►│
 │◄─ answer "hi" No. 1, ok ──────│
```

### 6.2 Discovery
```
 │── GetInfo     No. 2 ─────────►│
 │◄─ v1, firmware 1.0.3, max payload 256, "demo-board"
```

### 6.3 Noise on the line
```
 wire: [junk][damaged frame][good frame]
 device: skips junk → seal wrong on frame 2, drops it, counts it → reads frame 3
```

### 6.4 Lost response, safe retry
```
 │── Start motor No. 5 ─────────►│ ▶ motor starts
 │      ✕ response lost          │
 │── Start motor No. 5 (again) ─►│ same sender + No. + subject → cached answer, NOT run again
 │◄─ ok No. 5 ───────────────────│
```

### 6.5 Host lost
```
 │── Heartbeat (0.3 s) ─────────►│
 │   host crashes                │ ▶ 0.3 s without Heartbeat → StopAll
 │◄─ Event: Fault "link lost" ───│
```

### 6.6 Old host, new device
```
 old host: MotorMove(axis, target)          → device reads speed = 0 → uses default speed
 new host: MotorMove(axis, target, speed)   → device uses the given speed
```

### 6.7 Two hosts at once
```
 PC ──USB──┐                     device keeps one host slot per link + address
           ├──► device          ├─ slot 1: USB, 0x00   watchdog off (PC only watches)
 phone ─BLE┘                    └─ slot 2: BLE, 0x00   watchdog 0.3 s (phone drives)
 phone out of range → slot 2 runs out → StopAll + Fault link_lost (sent on every open link)
 the PC's own traffic cannot keep the device moving
```

## 7. Design goals and non-goals

| Goals | Non-goals in version 1 |
|---|---|
| One frame layout for every device and link | Own encryption: the link provides it (§9); signing is planned for 1.1 |
| Detect damage; resynchronise after noise | Routing across several hops |
| Safe retries; safe state when the link is lost | Several open requests per device |
| Grow without breaking old hosts or devices | Splitting one message over several frames |
| Small C code: no malloc, no OS needed | Self-describing payloads (the schema describes them) |

## 8. Conformance

A **conforming device** MUST:
1. Send and receive frames as in Part 1, and pass every test vector in `vectors/`.
2. Implement every message marked **Required** in Part 2 §4.
3. Implement a **Conditional** message whenever its condition holds.
4. Reply `unknown_msg` to any other request it does not implement.

A **conforming host** MUST send and receive frames as in Part 1, follow the exchange rules of
Part 1 §9, and accept payloads longer or shorter than it expects (Part 3 §2).

## 9. Security considerations

| Topic | Version 1 position |
|---|---|
| Confidentiality | None in the frame. Frames are plain bytes. Use HaoLink on wired links (UART, RS-485, USB) or on an encrypted link (below) |
| Wireless links | Not trusted. BLE MUST use an encrypted link with authenticated pairing (Part 1 §11.3). TCP, UDP and MQTT SHOULD run inside TLS (DTLS for UDP); plain only on a network the project controls. MQTT through a broker outside that network MUST use TLS and broker log-in |
| Authenticity | None in the frame: any party on the link can send any request. Physical safety MUST NOT depend on the host being honest: devices enforce their own limits (travel, current, interlocks). Message signing is planned for 1.1 (Part 1 Annex B) |
| Integrity | CRC-32 detects accidental damage only, not deliberate changes |
| Secrets | WiFi passwords and keys are write-only parameters (Part 2 §6.4), set only over a wired or encrypted link |
| Firmware upgrade | The image CRC proves the image is complete, not where it came from. A device that accepts upgrades over a wireless link SHOULD accept only images signed for it, checked by its boot loader (for example ESP32 Secure Boot v2 or MCUboot); UpgradeCommit then answers `failed` for an image that fails the check |
| Not inventing crypto | HaoLink uses the link's own security (BLE pairing, TLS) and, later, the signing scheme of MAVLink 2, not a scheme of its own |
| Resource use | `max_payload` bounds every buffer; the byte timeout frees a stuck receiver |

## 10. References

| Reference | Used for |
|---|---|
| RFC 2119, RFC 8174 | Key words MUST / SHOULD / MAY |
| CRC catalogue, "CRC-32/ISO-HDLC" (reveng.sourceforge.io) | CRC parameters |
| MAVLink 2 | Payload extension rules, schema check, heartbeat, routing by link, signing (Annex B), metadata cached by CRC |
| ArduPilot GCS failsafe | Watchdog per host |
| MCUmgr SMP over BLE | BLE binding shape |
| RFC 6762, RFC 6763 (mDNS, DNS-SD) | Finding devices on a network |
| Modbus over serial line | Addressing, stop-and-wait |
| MCUmgr / SMP | Firmware upload by offset |
| `docs/decisions.md` | Why each choice was made |

## 11. Change history

| Document version | Date | Author | Change |
|---|---|---|---|
| 0.1 | 2026-11-07 | Hao Tran | First draft: frame, core messages, growth rules |
| 0.2 | 2026-11-07 | Hao Tran | Professional form: document set, conventions, terms, overview, conformance, security, error table |
| 0.3 | 2026-11-07 | Hao Tran | Parts 1-3 updated with review fixes (reply-cache lifetime, job recovery, StopAll, shared buses, rule 2.7) |
| 0.4 | 2026-11-08 | Hao Tran | Named HaoLink. Open issues OI-1 to OI-4 accepted into Parts 1-3 |
| 0.5 | 2026-11-21 | Hao Tran | Part 4 (schema format) added. Message ids, fields and codes now come from `schema/core.toml`. No wire change |
| 0.6 | 2026-11-28 | Hao Tran | OI-5 to OI-11: terms link, host slot, write-only parameter; host addresses; security for wireless links, secrets and upgrades (§9). No frame byte changed |
