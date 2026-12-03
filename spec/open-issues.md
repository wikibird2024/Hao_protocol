# HaoLink Specification — Open Issues

Proposed changes that are not decided yet. None of them changes a byte of the frame.
When an issue is accepted, it moves into the parts and gets a row in `docs/decisions.md`.
Ids are never reused.

**Open now:** OI-12 to OI-19.

| Id | Title | Status | Now in | Idea from |
|---|---|---|---|---|
| OI-1 | Timeout and reply-cache lifetime per link | ✅ Accepted in 0.4 | Part 1 §9.3, §11.1 | CoAP (RFC 7252) |
| OI-2 | Cache only repeat-unsafe messages | ✅ Accepted in 0.4 | Part 1 §9.4, Part 2 §4, Part 3 rule 2.9 | CoAP / LWIG |
| OI-3 | Guideline for streaming sensor data | ✅ Accepted in 0.4 | Part 2 §9 | SenML (RFC 8428) |
| OI-4 | Log text and frames on one UART | ✅ Accepted in 0.4 | Part 1 §11.2 | Pigweed pw_hdlc |
| OI-5 | Several hosts and links: host addresses, a host is link + `src`, host slots | ✅ Accepted in 0.6 | Part 1 §5, §5.1, §9.4, §10 | MAVLink routing, ArduPilot |
| OI-6 | One watchdog per host, not one per device | ✅ Accepted in 0.6 | Part 2 §5.3 | ArduPilot GCS failsafe |
| OI-7 | BLE binding: one service, one characteristic, write + notify | ✅ Accepted in 0.6 | Part 1 §11.3 | MCUmgr SMP over BLE |
| OI-8 | Security on wireless links; signing layout kept for 1.1 | ✅ Accepted in 0.6 | Part 0 §9, Part 1 §4, Annex B | MAVLink 2 signing, PX4 |
| OI-9 | Text parameters and write-only parameters | ✅ Accepted in 0.6 | Part 2 §6 | MAVLink extended parameters |
| OI-10 | Finding devices: BLE scan, DNS-SD, RS-485 ping scan | ✅ Accepted in 0.6 | Part 1 §11.4 | DNS-SD (RFC 6763), Modbus |
| OI-11 | Hosts pick a schema by `schema_crc`; no schema download in v1 | ✅ Accepted in 0.6 | Part 3 §4 | MAVLink component metadata |
| OI-12 | MQTT topic names and online/offline state | 🟡 Open | — | Sparkplug B, Homie (to study) |
| OI-13 | Links that reorder frames (UDP): a late copy of a request runs twice | 🔴 Open, found by the model | — | CoAP duplicate detection (RFC 7252 §4.5), RFC 1982 |
| OI-14 | Gateways: a board that forwards for boards behind it | 🟡 Open | — | MAVLink routing, Modbus gateways |
| OI-15 | CAN and CAN FD binding | 🟡 Open | — | ISO-TP (ISO 15765-2), DroneCAN transfers |
| OI-16 | Sleeping devices (battery) and the watchdog | 🟡 Open | — | LwM2M queue mode, BLE connection parameters |
| OI-17 | Signing in 1.1: key setup and mixed signed/unsigned links | 🟡 Open (layout fixed in 0.6) | Annex B | MAVLink 2 signing, PX4 |
| OI-18 | Freeze a small upgrade set for boot loaders | 🟡 Open | — | UAVCAN v0 → v1 (shipped boot loaders) |
| OI-19 | Registry of shared module id blocks, with a clash check | 🟡 Open | — | MAVLink `all.xml`, Cyphal regulated ids |

## OI-12: MQTT topics (open)

Part 1 §11 says how frames ride in MQTT messages, but not on which topics, how a host finds a device
through a broker, or how it learns that a device went offline. Ideas to study before deciding:
one topic per device and direction under a project prefix, and a retained "online" message with the
broker's Last Will set to "offline". Not needed for the first bench tests (USB, BLE, TCP).

## OI-13: Links that reorder frames (open)

**Problem.** The reply cache holds only the last response per host (Part 1 §9.4). On a link that can
deliver frames out of order (UDP), a late copy of request 1 can reach the device after request 2 has run.
Its txn no longer matches the cache, so the device runs request 1 again: a repeat-unsafe command
(MoveBy, Reset) happens twice.

**Evidence.** `tools/model_exchange.py` (and `spec/model/Exchange.tla`) finds it in 7 steps: send,
retry, run, answer, next request runs, late retry runs again. On links that keep order (UART, TCP, BLE,
MQTT per topic) the same model finds no such path.

**Ideas.**
1. The device drops a request whose txn is *behind* the cached txn by less than half the txn space
   (serial-number order, RFC 1982). The model case `udp_fixed` finds no broken rule. Cost: none in RAM.
   Open point: a host that restarts on the same link and address within the cache lifetime, with a random
   txn that happens to be "behind", is ignored until the cache expires (at most the lifetime).
2. Say that UDP carries only repeat-safe requests, or needs a layer that keeps order.
3. A window of recent txns per host (CoAP style). More RAM; no gain over idea 1 for stop-and-wait.

**Needed by:** any UDP use. Not needed for UART, RS-485, USB, TCP, BLE or MQTT.

## OI-14: Gateways (open)

A board that talks to boards behind it (an ESP32 on WiFi in front of an RS-485 bus) needs rules: which
addresses it answers for, how a host finds the boards behind it, how timeouts add up across two links,
and whether the gateway's watchdog covers the boards behind it. Multi-hop routing is a v1 non-goal
(Part 0 §7). Idea to study: the gateway is a *host* on its downstream bus and a *device* upstream, and
forwards by address like MAVLink routing; timeouts per hop add.

## OI-15: CAN and CAN FD (open)

A CAN frame holds 8 bytes (CAN FD: 64), so a HaoLink frame does not fit in one. Ideas: carry the frame
as a byte stream over ISO-TP (ISO 15765-2), which already handles segmentation and flow control; or one
HaoLink frame per CAN FD frame when the payload is small. The CAN id would carry the HaoLink address.
Study DroneCAN multi-frame transfers before deciding.

## OI-16: Sleeping devices (open)

A battery device sleeps most of the time; an armed watchdog would fire while it sleeps, and the host
would time out. Ideas: the host disarms its watchdog before the device sleeps (nothing moves while
asleep); the device sends an event before it sleeps and after it wakes; the host keeps requests in a
queue until the wake event (LwM2M queue mode). Needed only for battery projects.

## OI-17: Signing key setup and mixed links (open)

The layout is fixed (Part 1 Annex B). Still open, from MAVLink's experience: how the key reaches the
device (MAVLink: only over a secure wired link), which requests a signing device still accepts unsigned
(StopAll MUST stay accepted: a safety stop must never wait for a key), the timestamp source after a
reset, and how one link mixes signed and unsigned hosts. Decide before 1.1.

## OI-18: Upgrade set for boot loaders (open)

Boards already sold keep their boot loader; UAVCAN's move from v0 to v1 was held back because shipped
boot loaders spoke only v0. Idea: name a minimal set a boot loader MUST speak forever (Ping, GetInfo,
StopAll, UpgradeBegin/Write/Commit/Abort, Reset) and freeze it in 1.0, with its own vectors.

## OI-19: Module id registry (open)

Shared modules get blocks of 16 ids in `0x0100`-`0x0FFF` (Part 2 §2), but nothing stops two modules from
taking the same block. MAVLink found the same problem with dialects and checks all of them together
(`all.xml`); Cyphal keeps a public list of fixed ids. Idea: `schema/modules/` holds every shared module,
and `tools/haolink_gen.py --check` fails when two blocks overlap. Project ids (`0x1000`+) stay free;
hosts tell projects apart by `schema_crc` (Part 3 §4).
