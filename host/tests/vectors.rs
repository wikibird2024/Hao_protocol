//! Every vector in ../vectors must pass (CLAUDE.md: vectors/ is the contract).

use std::path::PathBuf;

use haolink::frame::{self, Header, Receiver};
use haolink::messages::{self, msg};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn vectors(name: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(root().join("vectors").join(name)).expect("vector file");
    let file: Value = serde_json::from_str(&text).expect("vector JSON");
    file["vectors"].as_array().expect("vectors list").clone()
}

fn hex(value: &Value) -> Vec<u8> {
    let text = value.as_str().expect("hex string");
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex")).collect()
}

fn number(value: &Value) -> u64 {
    value.as_u64().expect("number")
}

#[test]
fn crc_vectors() {
    for vector in vectors("crc.json") {
        let input = hex(&vector["input"]);
        let (first, second) = input.split_at(input.len() / 2);
        assert_eq!(u64::from(frame::crc32(&input)), number(&vector["crc"]), "{}", vector["name"]);
        assert_eq!(u64::from(frame::crc32_update(frame::crc32(first), second)), number(&vector["crc"]));
    }
}

#[test]
fn frame_vectors() {
    for vector in vectors("frames.json") {
        let header = Header {
            version: number(&vector["version"]) as u8,
            flags: number(&vector["flags"]) as u8,
            msg_id: number(&vector["msg_id"]) as u16,
            txn: number(&vector["txn"]) as u16,
            dst: number(&vector["dst"]) as u8,
            src: number(&vector["src"]) as u8,
            status: number(&vector["status"]) as u8,
            reserved: [0; 3],
        };
        let payload = hex(&vector["payload"]);
        let expected = hex(&vector["frame"]);
        assert_eq!(frame::build(&header, &payload).expect("fits"), expected, "{}", vector["name"]);
        let parsed = frame::parse(&expected);
        assert_eq!(parsed.header, header, "{}", vector["name"]);
        assert_eq!(parsed.payload, payload);
    }
}

fn run_stream(vector: &Value, piece_size: usize) {
    let input = hex(&vector["input"]);
    let mut receiver = Receiver::new(number(&vector["max_payload"]) as usize);
    let mut frames = Vec::new();
    for piece in input.chunks(piece_size.max(1)) {
        frames.extend(receiver.push(piece));
    }
    let expected: Vec<Vec<u8>> = vector["frames"].as_array().expect("frames").iter().map(hex).collect();
    assert_eq!(frames, expected, "{} in pieces of {piece_size}", vector["name"]);
    assert_eq!(u64::from(receiver.crc_errors), number(&vector["crc_errors"]), "{}", vector["name"]);
    assert_eq!(u64::from(receiver.bad_headers), number(&vector["bad_headers"]), "{}", vector["name"]);
}

#[test]
fn stream_vectors() {
    for vector in vectors("streams.json") {
        let len = hex(&vector["input"]).len();
        run_stream(&vector, len); // all at once
        run_stream(&vector, 1); // byte by byte
        run_stream(&vector, 20); // smallest BLE pieces (Part 1 §11.3 rule 4)
    }
}

fn schema() -> toml::Value {
    let text = std::fs::read_to_string(root().join("schema").join("core.toml")).expect("schema");
    text.parse::<toml::Value>().expect("schema TOML")
}

fn encode_scalar(type_name: &str, value: &Value) -> Vec<u8> {
    match type_name {
        "u8" => vec![number(value) as u8],
        "i8" => (value.as_i64().expect("i8") as i8).to_le_bytes().to_vec(),
        "bool" => vec![u8::from(value.as_bool().expect("bool"))],
        "u16" => (number(value) as u16).to_le_bytes().to_vec(),
        "i16" => (value.as_i64().expect("i16") as i16).to_le_bytes().to_vec(),
        "u32" => (number(value) as u32).to_le_bytes().to_vec(),
        "i32" => (value.as_i64().expect("i32") as i32).to_le_bytes().to_vec(),
        "f32" => (value.as_f64().expect("f32") as f32).to_le_bytes().to_vec(),
        "u64" => number(value).to_le_bytes().to_vec(),
        "i64" => value.as_i64().expect("i64").to_le_bytes().to_vec(),
        other => panic!("unknown type {other}"),
    }
}

#[test]
fn payload_vectors() {
    let schema = schema();
    let messages = schema["message"].as_array().expect("messages");
    for vector in vectors("payloads.json") {
        let name = vector["message"].as_str().expect("name");
        let part = vector["part"].as_str().expect("part");
        let message = messages.iter().find(|one| one["name"].as_str() == Some(name)).expect("message in schema");
        let mut payload = Vec::new();
        for field in message[part].as_array().expect("fields") {
            let type_name = field["type"].as_str().expect("type");
            let value = &vector["values"][field["name"].as_str().expect("field name")];
            match type_name {
                "bytes" => payload.extend(hex(value)),
                "str" => {
                    let text = value.as_str().expect("text").as_bytes();
                    payload.push(text.len() as u8);
                    payload.extend_from_slice(text);
                }
                array if array.ends_with(']') => {
                    let item = &array[..array.find('[').expect("array")];
                    for one in value.as_array().expect("list") {
                        payload.extend(encode_scalar(item, one));
                    }
                }
                scalar => payload.extend(encode_scalar(scalar, value)),
            }
        }
        assert_eq!(payload, hex(&vector["payload"]), "{name} {part}");
        if name == "GetInfo" {
            let info = messages::DeviceInfo::decode(&payload);
            assert_eq!(info.name, vector["values"]["name"].as_str().expect("name"));
            assert_eq!(u64::from(info.max_payload), number(&vector["values"]["max_payload"]));
        }
    }
}

/// The ids and codes written in src/messages.rs must match schema/core.toml.
#[test]
fn ids_match_the_schema() {
    let schema = schema();
    let ours = [
        ("Ping", msg::PING), ("GetInfo", msg::GET_INFO), ("Heartbeat", msg::HEARTBEAT),
        ("GetStats", msg::GET_STATS), ("Reset", msg::RESET), ("StopAll", msg::STOP_ALL),
        ("ParamGet", msg::PARAM_GET), ("ParamSet", msg::PARAM_SET), ("Log", msg::LOG), ("Fault", msg::FAULT),
        ("JobDone", msg::JOB_DONE), ("Boot", msg::BOOT), ("UpgradeBegin", msg::UPGRADE_BEGIN),
        ("UpgradeWrite", msg::UPGRADE_WRITE), ("UpgradeCommit", msg::UPGRADE_COMMIT),
        ("UpgradeAbort", msg::UPGRADE_ABORT),
    ];
    let messages = schema["message"].as_array().expect("messages");
    assert_eq!(messages.len(), ours.len(), "a core message is missing in src/messages.rs");
    for (name, id) in ours {
        let message = messages.iter().find(|one| one["name"].as_str() == Some(name)).expect(name);
        assert_eq!(message["id"].as_integer(), Some(i64::from(id)), "{name}");
        assert_eq!(messages::message_name(id), name);
    }
    for value in schema["enum"]["status"]["values"].as_array().expect("status") {
        let code = value["value"].as_integer().expect("code") as u8;
        assert_eq!(messages::status_name(code), value["name"].as_str().expect("name"));
    }
    for value in schema["enum"]["param_type"]["values"].as_array().expect("param types") {
        let code = value["value"].as_integer().expect("code") as u8;
        assert_eq!(messages::param_type_code(value["name"].as_str().expect("name")), Some(code));
    }
}
