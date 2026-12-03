#!/usr/bin/env python3
"""HaoLink schema tool: checks a schema file (spec/schema-format.md) and generates code and docs from it.

  python3 tools/haolink_gen.py                      core: update the spec tables and c/haolink_core_messages.h
  python3 tools/haolink_gen.py --check              core: exit 1 if a generated file is out of date
  python3 tools/haolink_gen.py FILE.toml --out DIR  module or project: <name>_messages.h and .md in DIR
  add --base OLD.toml                               also check the growth rules (Part 3 §2) against OLD

Stdlib only (Python 3.11+ for tomllib).
"""
import argparse
import json
import re
import sys
import tomllib
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CORE_SCHEMA = ROOT / "schema" / "core.toml"
MODULE_DIR = ROOT / "schema" / "modules"
CORE_HEADER = ROOT / "c" / "haolink_core_messages.h"
FRAME_SPEC = ROOT / "spec" / "frame.md"
MESSAGE_SPEC = ROOT / "spec" / "core-messages.md"
WIRESHARK_PLUGIN = ROOT / "tools" / "wireshark" / "haolink.lua"

SCALAR_SIZES = {"u8": 1, "i8": 1, "bool": 1, "u16": 2, "i16": 2, "u32": 4, "i32": 4, "f32": 4, "u64": 8, "i64": 8}
ENUM_TYPES = {"u8": 0xFF, "u16": 0xFFFF}  # C enums are int, so no u32 enums
ID_RANGES = {"core": (0x0001, 0x00FF), "module": (0x0100, 0x0FFF), "project": (0x1000, 0xFFFF)}
PAYLOADS = {"request": ("request", "response"), "event": ("payload",)}
SUPPORT = {"required": "Required", "optional": "Optional", "conditional": "Conditional"}
C_DIRECTIONS = {"request": "REQ", "response": "RSP", "payload": "EVT"}
ALLOWED_KEYS = {
    "top": {"schema", "enum", "message"},
    "schema": {"name", "kind", "block", "uses", "doc"},
    "enum": {"type", "values", "ranges", "doc"},
    "value": {"value", "name", "deprecated", "doc"},
    "range": {"first", "last", "label", "doc"},
    "message": {"id", "name", "kind", "support", "support_doc", "broadcast_ok", "repeat_safe", "deprecated", "doc",
                "request", "response", "payload"},
    "field": {"name", "type", "enum", "added", "deprecated", "doc"},
}
REQUIRED_KEYS = {
    "top": {"schema"},
    "schema": {"name", "kind"},
    "enum": {"type", "values"},
    "value": {"value", "name"},
    "range": {"first", "last"},
    "message": {"id", "name", "kind"},
    "field": {"name", "type"},
}
SNAKE = re.compile(r"[a-z][a-z0-9_]*")
CAMEL = re.compile(r"[A-Z][A-Za-z0-9]*")
TYPE = re.compile(r"([a-z0-9]+)(?:\[([1-9][0-9]*)\])?")


class SchemaError(Exception):
    pass


# ── Checking ────────────────────────────────────────────────────────────────────────────────────

def is_int(value):
    return isinstance(value, int) and not isinstance(value, bool)


def is_name(pattern, value):
    return isinstance(value, str) and pattern.fullmatch(value) is not None


def check_table(table, kind, where):
    if not isinstance(table, dict):
        raise SchemaError(f"{where}: must be a table")
    unknown = set(table) - ALLOWED_KEYS[kind]
    missing = REQUIRED_KEYS[kind] - set(table)
    if unknown:
        raise SchemaError(f"{where}: unknown key(s) {sorted(unknown)}")
    if missing:
        raise SchemaError(f"{where}: missing key(s) {sorted(missing)}")
    for key, value in table.items():
        if (key == "doc" or key.endswith("_doc")) and not isinstance(value, str):
            raise SchemaError(f"{where}: {key} must be text")
        if key in ("deprecated", "added", "broadcast_ok", "repeat_safe") and not isinstance(value, bool):
            raise SchemaError(f"{where}: {key} must be true or false")


def check_list(value, where):
    if not isinstance(value, list):
        raise SchemaError(f"{where}: must be a list")
    return value


def field_size(type_name, where=""):
    """(size in bytes, is_fixed). For str and bytes the size is the smallest one."""
    match = TYPE.fullmatch(type_name) if isinstance(type_name, str) else None
    if match and match[1] in SCALAR_SIZES:
        return SCALAR_SIZES[match[1]] * int(match[2] or 1), True
    if type_name == "str":
        return 1, False
    if type_name == "bytes":
        return 0, False
    raise SchemaError(f"{where}: unknown type {type_name!r} (Part 2 §3)")


def check_fields(fields, enums, where):
    names, seen_added = set(), False
    for index, field in enumerate(check_list(fields, where)):
        check_table(field, "field", f"{where} field #{index + 1}")
        place = f"{where} field {field['name']}"
        if not is_name(SNAKE, field["name"]) or field["name"] in names:
            raise SchemaError(f"{place}: name must be snake_case and unique")
        names.add(field["name"])
        field_size(field["type"], place)
        if field["type"] == "bytes" and index != len(fields) - 1:
            raise SchemaError(f"{place}: bytes is allowed only as the last field (Part 2 §3)")
        if "enum" in field:
            enum = enums.get(field["enum"])
            if enum is None or enum["type"] != field["type"]:
                raise SchemaError(f"{place}: enum {field['enum']!r} is unknown or not of type {field['type']}")
        is_added = field.get("added", False)
        if seen_added and not is_added:
            raise SchemaError(f"{place}: a first-version field cannot follow an added one (Part 3 rule 2.1)")
        seen_added = seen_added or is_added


def check_enum(enum, where):
    check_table(enum, "enum", where)
    top = ENUM_TYPES.get(enum["type"])
    if top is None:
        raise SchemaError(f"{where}: type must be one of {sorted(ENUM_TYPES)}")
    spans, names = [], set()
    for value in check_list(enum["values"], f"{where} values"):
        check_table(value, "value", where)
        if not is_int(value["value"]) or not 0 <= value["value"] <= top:
            raise SchemaError(f"{where} {value['name']}: value must fit in {enum['type']}")
        if not is_name(SNAKE, value["name"]) or value["name"] in names:
            raise SchemaError(f"{where} {value['name']}: name must be snake_case and unique")
        names.add(value["name"])
        spans.append((value["value"], value["value"]))
    for span in check_list(enum.get("ranges", []), f"{where} ranges"):
        check_table(span, "range", where)
        if not (is_int(span["first"]) and is_int(span["last"]) and 0 <= span["first"] <= span["last"] <= top):
            raise SchemaError(f"{where}: range {span['first']}-{span['last']} must fit in {enum['type']}")
        spans.append((span["first"], span["last"]))
    spans.sort()
    for before, after in zip(spans, spans[1:]):
        if after[0] <= before[1]:
            raise SchemaError(f"{where}: code {after[0]} is used twice")


def validate(schema, where, used):
    """Raise SchemaError when schema breaks a rule of Part 4. used: the schemas it builds on (core first)."""
    check_table(schema, "top", where)
    info = schema["schema"]
    check_table(info, "schema", f"{where} [schema]")
    kind = info["kind"]
    if kind not in ID_RANGES:
        raise SchemaError(f"{where}: kind must be one of {sorted(ID_RANGES)}")
    if not is_name(SNAKE, info["name"]) or (info["name"] == "core") != (kind == "core"):
        raise SchemaError(f"{where}: name must be snake_case; only the core schema is named core")
    low, high = ID_RANGES[kind]
    if kind == "module":
        block = info.get("block")
        if not is_int(block) or block % 16 or not low <= block <= high:
            raise SchemaError(f"{where}: a module needs block = a multiple of 16 in 0x0100-0x0FF0")
        low, high = block, block + 15
    elif "block" in info:
        raise SchemaError(f"{where}: only a module has a block")
    uses = check_list(info.get("uses", []), f"{where} uses")
    if uses and kind != "project":
        raise SchemaError(f"{where}: only a project lists uses")

    enums = {name: enum for other in used for name, enum in other.get("enum", {}).items()}
    own_enums = schema.get("enum", {})
    if not isinstance(own_enums, dict):
        raise SchemaError(f"{where}: enum must be a table")
    for name, enum in own_enums.items():
        if not is_name(SNAKE, name) or name in enums:
            raise SchemaError(f"{where} enum {name}: name must be snake_case and not used before")
        check_enum(enum, f"{where} enum {name}")
        enums[name] = enum

    ids = {message["id"] for other in used for message in other.get("message", [])}
    names = {message["name"] for other in used for message in other.get("message", [])}
    for index, message in enumerate(check_list(schema.get("message", []), f"{where} message")):
        check_table(message, "message", f"{where} message #{index + 1}")
        place = f"{where} message {message['name']}"
        if not is_name(CAMEL, message["name"]) or message["name"] in names:
            raise SchemaError(f"{place}: name must be CamelCase and unique")
        if not is_int(message["id"]) or not low <= message["id"] <= high or message["id"] in ids:
            raise SchemaError(f"{place}: id must be unique and in 0x{low:04X}-0x{high:04X} (Part 2 §2)")
        names.add(message["name"])
        ids.add(message["id"])
        if message["kind"] not in PAYLOADS:
            raise SchemaError(f"{place}: kind must be request or event")
        if "support" in message and message["support"] not in SUPPORT:
            raise SchemaError(f"{place}: support must be one of {sorted(SUPPORT)}")
        if kind == "core" and "support" not in message:
            raise SchemaError(f"{place}: a core message needs support (Part 0 §8)")
        if message["kind"] == "request" and "repeat_safe" not in message:
            raise SchemaError(f"{place}: a request needs repeat_safe (Part 2 §4)")
        if message["kind"] == "event" and ("repeat_safe" in message or "broadcast_ok" in message):
            raise SchemaError(f"{place}: an event has no repeat_safe or broadcast_ok")
        for key in ("request", "response", "payload"):
            if key in message and key not in PAYLOADS[message["kind"]]:
                raise SchemaError(f"{place}: a {message['kind']} has no {key}")
        for key in PAYLOADS[message["kind"]]:
            check_fields(message.get(key, []), enums, f"{place} {key}")


def check_growth(old, new):
    """The growth rules of Part 3 §2 between two versions of one schema file."""
    new_messages = {message["id"]: message for message in new.get("message", [])}
    for old_message in old.get("message", []):
        place = f"message {old_message['name']} (0x{old_message['id']:04X})"
        message = new_messages.get(old_message["id"])
        if message is None:
            raise SchemaError(f"{place}: removed; mark it deprecated instead (Part 3 rule 2.5)")
        for key, rule in (("name", "2.5"), ("kind", "2.5"), ("repeat_safe", "2.9")):
            if message.get(key) != old_message.get(key):
                raise SchemaError(f"{place}: {key} changed (Part 3 rule {rule})")
        for key in PAYLOADS[old_message["kind"]]:
            old_fields, fields = old_message.get(key, []), message.get(key, [])
            if len(fields) < len(old_fields):
                raise SchemaError(f"{place} {key}: a field was removed (Part 3 rule 2.5)")
            for old_field, field in zip(old_fields, fields):
                shape = ("name", "type", "enum", "added")
                if [field.get(item) for item in shape] != [old_field.get(item) for item in shape]:
                    raise SchemaError(f"{place} {key} field {old_field['name']}: changed (Part 3 rules 2.1, 2.5, 2.6)")
            for field in fields[len(old_fields):]:
                if not field.get("added"):
                    raise SchemaError(f"{place} {key} field {field['name']}: a new field needs added = true "
                                      "(Part 3 rules 2.2, 2.8)")
    new_enums = new.get("enum", {})
    for name, old_enum in old.get("enum", {}).items():
        enum = new_enums.get(name)
        if enum is None or enum["type"] != old_enum["type"]:
            raise SchemaError(f"enum {name}: removed or type changed (Part 3 rules 2.5, 2.6)")
        new_values = {value["value"]: value["name"] for value in enum["values"]}
        for value in old_enum["values"]:
            if new_values.get(value["value"]) != value["name"]:
                raise SchemaError(f"enum {name} code {value['value']}: removed or renamed (Part 3 rule 2.5)")


def read_toml(path):
    with open(path, "rb") as file:
        return tomllib.load(file)


def find_module(name, folder):
    for candidate in (folder / f"{name}.toml", MODULE_DIR / f"{name}.toml"):
        if candidate.is_file():
            return candidate
    raise SchemaError(f"module {name!r}: no {name}.toml next to the project or in schema/modules/")


def load_set(path):
    """The schema at path with every schema it builds on, core first (the order of the schema CRC)."""
    path = Path(path)
    schema = read_toml(path)
    chain = [(path, schema)]
    info = schema.get("schema", {}) if isinstance(schema.get("schema"), dict) else {}
    if info.get("kind") != "core":
        uses = info.get("uses", []) if isinstance(info.get("uses"), list) else []
        modules = [find_module(name, path.parent) for name in uses]
        chain = [(CORE_SCHEMA, read_toml(CORE_SCHEMA))] + [(module, read_toml(module)) for module in modules] + chain
    for index, (item_path, item) in enumerate(chain):
        validate(item, item_path.name, [schema_ for _, schema_ in chain[:index]])
        if 0 < index < len(chain) - 1 and item["schema"]["kind"] != "module":
            raise SchemaError(f"{item_path.name}: used by {path.name} but is not a module")
    return [item for _, item in chain]


def strip_docs(value):
    if isinstance(value, dict):
        return {key: strip_docs(item) for key, item in value.items() if key != "doc" and not key.endswith("_doc")}
    if isinstance(value, list):
        return [strip_docs(item) for item in value]
    return value


def schema_crc(chain):
    """CRC-32 of the canonical form (Part 4 §6): the schemas as JSON, doc text removed, keys sorted."""
    text = json.dumps([strip_docs(schema) for schema in chain], sort_keys=True, separators=(",", ":"),
                      ensure_ascii=False)
    return zlib.crc32(text.encode("utf-8"))


# ── Markdown ────────────────────────────────────────────────────────────────────────────────────

def cell(text):
    return text.replace("|", "\\|")


def shown_name(item):
    return item["name"] + (" (deprecated)" if item.get("deprecated") else "")


def code_text(number, enum_type):
    return str(number) if enum_type == "u8" else f"`0x{number:0{SCALAR_SIZES[enum_type] * 2}X}`"


def inline_values(enum):
    """Small enums are listed inside the field's meaning; big ones get their own table."""
    if enum.get("ranges") or len(enum["values"]) > 8:
        return ""
    return " · ".join(f"`{value['value']}` {value['name']}" for value in enum["values"])


def field_table(fields, enums):
    rows = ["| Offset | Field | Type | Meaning |", "|---|---|---|---|"]
    offset = 0
    for field in fields:
        meaning = field.get("doc", "")
        values = inline_values(enums[field["enum"]]) if "enum" in field else ""
        if values:
            meaning = f"{meaning}: {values}" if meaning else values
        if field.get("added"):
            meaning = f"{meaning} (added later: reads 0 when missing, Part 3 rule 2.2)".strip()
        rows.append(f"| {'—' if offset is None else offset} | {shown_name(field)} | {field['type']} | {cell(meaning)} |")
        size, is_fixed = field_size(field["type"])
        offset = offset + size if offset is not None and is_fixed else None
    return "\n".join(rows)


def message_block(message, enums):
    parts = []
    for key in PAYLOADS[message["kind"]]:
        fields = message.get(key, [])
        label = key.capitalize()
        parts.append(f"**{label}:**\n\n{field_table(fields, enums)}" if fields else f"**{label}:** empty.")
    return "\n\n".join(parts)


def support_text(message):
    if "support" not in message:
        return "—"
    text = SUPPORT[message["support"]]
    if "support_doc" in message:
        text += (": " if message["support"] == "conditional" else ", ") + message["support_doc"]
    return text


def summary_table(messages, sections=None):
    header = ["id", "Name", "Kind", "Device support", "Broadcast OK", "Repeat-safe"] + (["§"] if sections else [])
    rows = ["| " + " | ".join(header) + " |", "|" + "---|" * len(header)]
    for message in messages:
        is_request = message["kind"] == "request"
        cells = [f"`0x{message['id']:04X}`", shown_name(message), message["kind"], cell(support_text(message)),
                 "✔" if message.get("broadcast_ok") else "",
                 ("✔" if message["repeat_safe"] else "✘") if is_request else "—"]
        cells += [sections[message["name"]]] if sections else []
        rows.append("| " + " | ".join(cells) + " |")
    return "\n".join(rows)


def enum_table(enum):
    kind = enum["type"]
    rows = [(value["value"], code_text(value["value"], kind), shown_name(value), value.get("doc", ""))
            for value in enum["values"]]
    for span in enum.get("ranges", []):
        first, last = span["first"], span["last"]
        shown = code_text(first, kind) if first == last else f"{code_text(first, kind)}-{code_text(last, kind)}"
        rows.append((first, shown, span.get("label", "—"), span.get("doc", "")))
    if not any(doc for *_, doc in rows):
        return "\n".join(["| Code | Name |", "|---|---|"] + [f"| {shown} | {cell(name)} |" for _, shown, name, _ in sorted(rows)])
    lines = ["| Code | Name | Meaning |", "|---|---|---|"]
    lines += [f"| {shown} | {cell(name)} | {cell(doc)} |" for _, shown, name, doc in sorted(rows)]
    return "\n".join(lines)


BLOCK = re.compile(r"(<!-- haolink:(\w+)(?: (\w+))? -->\n).*?(<!-- /haolink -->)", re.S)
HEADING = re.compile(r"^### (\d+\.\d+) (\w+) \(`0x([0-9A-Fa-f]{4})`\)", re.M)


def fill_blocks(text, render):
    """Replace the text between each <!-- haolink:KIND NAME --> and <!-- /haolink --> marker."""
    return BLOCK.sub(lambda match: f"{match[1]}\n{render(match[2], match[3])}\n\n{match[4]}", text)


def message_sections(spec, messages):
    """Section number of each message heading; a heading and the schema must agree on name and id."""
    sections = {}
    for number, name, id_text in HEADING.findall(spec):
        if name not in messages:
            raise SchemaError(f"spec/core-messages.md §{number}: {name} is not in schema/core.toml")
        if int(id_text, 16) != messages[name]["id"]:
            raise SchemaError(f"spec/core-messages.md §{number}: {name} id differs from schema/core.toml")
        sections[name] = number
    missing = sorted(set(messages) - set(sections))
    if missing:
        raise SchemaError(f"spec/core-messages.md: no '### n.m Name (`0x....`)' heading for {missing}")
    return sections


def core_outputs(chain):
    core = chain[-1]
    enums = core.get("enum", {})
    messages = {message["name"]: message for message in core.get("message", [])}
    sections = message_sections(MESSAGE_SPEC.read_text(encoding="utf-8"), messages)
    seen = set()

    def render(kind, name):
        seen.add((kind, name))
        if kind == "summary" and name is None:
            return summary_table(core["message"], sections)
        if kind == "message" and name in messages:
            return message_block(messages[name], enums)
        if kind == "enum" and name in enums:
            return enum_table(enums[name])
        raise SchemaError(f"unknown generated block 'haolink:{kind} {name}'")

    outputs = {path: fill_blocks(path.read_text(encoding="utf-8"), render) for path in (FRAME_SPEC, MESSAGE_SPEC)}
    missing = sorted(name for name in messages if ("message", name) not in seen)
    if missing or ("summary", None) not in seen:
        raise SchemaError(f"spec/core-messages.md: missing a 'haolink:summary' block or message blocks for {missing}")
    outputs[CORE_HEADER] = c_header(chain, "HAO_LINK", "haolink_core_messages.h", "schema/core.toml")
    outputs[WIRESHARK_PLUGIN] = wireshark_lua(chain)
    return outputs


def reference_markdown(chain, source):
    schema = chain[-1]
    info = schema["schema"]
    enums = {name: enum for item in chain for name, enum in item.get("enum", {}).items()}
    uses = ", ".join(["core"] + info.get("uses", []))
    lines = [f"# {info['name']} messages", "",
             f"Generated by `tools/haolink_gen.py` from `{source}`. Do not edit: change the schema and run it again.",
             "", "| Item | Value |", "|---|---|", f"| Kind | {info['kind']} |", f"| Uses | {uses} |",
             f"| Schema CRC | `0x{schema_crc(chain):08X}` (GetInfo.schema_crc) |", ""]
    if "doc" in info:
        lines += [info["doc"], ""]
    lines += ["## Messages", "", summary_table(schema.get("message", [])), ""]
    for message in schema.get("message", []):
        lines += [f"### {message['name']} (`0x{message['id']:04X}`)", ""]
        if "doc" in message:
            lines += [message["doc"], ""]
        lines += [message_block(message, enums), ""]
    if schema.get("enum"):
        lines += ["## Codes", ""]
        for name, enum in schema["enum"].items():
            lines += [f"### {name}", ""] + ([enum["doc"], ""] if "doc" in enum else []) + [enum_table(enum), ""]
    return "\n".join(lines)


# ── C ───────────────────────────────────────────────────────────────────────────────────────────

def upper_snake(name):
    return re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", name).upper()


def min_len(fields):
    """Shortest valid payload: the first-version fields only (Part 3 rule 2.8)."""
    return sum(field_size(field["type"])[0] for field in fields if not field.get("added"))


def c_header(chain, prefix, file_name, source):
    schema = chain[-1]
    guard = file_name.replace(".", "_").upper()
    lines = [f"/* Generated by tools/haolink_gen.py from {source}. Do not edit: change the schema and run it again. */",
             f"#ifndef {guard}", f"#define {guard}", "",
             "/* CRC-32 of the canonical schema (Part 4 §6); a device reports it in GetInfo.schema_crc. */",
             f"#define {prefix}_SCHEMA_CRC 0x{schema_crc(chain):08X}U", ""]
    for name, enum in schema.get("enum", {}).items():
        lines.append("typedef enum {")
        for value in enum["values"]:
            number = value["value"] if enum["type"] == "u8" else f"0x{value['value']:04X}"
            lines.append(f"    {prefix}_{name.upper()}_{value['name'].upper()} = {number}U,")
        lines += [f"}} {prefix.lower()}_{name}_t;", ""]
    messages = schema.get("message", [])
    if messages:
        lines.append("/* Message ids */")
        lines += [f"#define {prefix}_MSG_{upper_snake(message['name'])} 0x{message['id']:04X}U" for message in messages]
        lines += ["", "/* One row per message: X(NAME, id, is_event, is_broadcast_ok, is_repeat_safe, min_len).",
                  "   min_len is the shortest request or event payload: the first-version fields only. */",
                  f"#define {prefix}_MESSAGE_LIST(X) \\"]
        rows = []
        for message in messages:
            is_event = message["kind"] == "event"
            fields = message.get("payload" if is_event else "request", [])
            rows.append(f"    X({upper_snake(message['name'])}, 0x{message['id']:04X}U, {int(is_event)}, "
                        f"{int(message.get('broadcast_ok', False))}, {int(message.get('repeat_safe', False))}, "
                        f"{min_len(fields)}U)")
        lines += [row + " \\" for row in rows[:-1]] + [rows[-1], ""]
    for message in messages:
        for key in PAYLOADS[message["kind"]]:
            fields = message.get(key, [])
            if not fields:
                continue
            base = f"{prefix}_{upper_snake(message['name'])}_{C_DIRECTIONS[key]}"
            lines.append(f"/* {message['name']} {key} */")
            offset = 0
            for field in fields:
                size, is_fixed = field_size(field["type"])
                lines.append(f"#define {base}_{field['name'].upper()}_OFFSET {offset}U")
                if "[" in field["type"]:
                    lines.append(f"#define {base}_{field['name'].upper()}_SIZE {size}U")
                if not is_fixed:
                    break  # later fields have no fixed offset
                offset += size
            lines += [f"#define {base}_MIN_LEN {min_len(fields)}U", ""]
    lines.append(f"#endif /* {guard} */")
    return "\n".join(lines) + "\n"


# ── Wireshark plugin ───────────────────────────────────────────────────────────────────────────────

LUA_FIELD_TYPES = {"u8": "uint8", "i8": "int8", "u16": "uint16", "i16": "int16", "u32": "uint32", "i32": "int32",
                   "u64": "uint64", "i64": "int64", "f32": "float", "bool": "uint8"}

LUA_TEMPLATE = r"""-- Generated by tools/haolink_gen.py from schema/core.toml. Do not edit: change the schema and run it again.
-- HaoLink dissector for Wireshark 4.x (Lua 5.2 to 5.4). Install: copy to ~/.local/lib/wireshark/plugins/
-- or run tshark/wireshark with -X lua_script:tools/wireshark/haolink.lua
-- Decodes: TCP port 7720 (the fake device; Decode As... for other ports), and captures of a serial
-- line with link type USER0 (147), one or more frames per record. Checks the CRC (Part 1 §7).

local haolink = Proto("haolink", "HaoLink")
local HEADER_SIZE = 16
local OVERHEAD = 20
local TCP_PORT = 7720

local KINDS = { [0] = "request", [1] = "response", [2] = "event", [3] = "not used" }
local MESSAGES = {
@MESSAGES@
}
@ENUMS@
local fields = haolink.fields
fields.magic = ProtoField.uint16("haolink.magic", "Magic", base.HEX)
fields.version = ProtoField.uint8("haolink.version", "Version")
fields.flags = ProtoField.uint8("haolink.flags", "Flags", base.HEX)
fields.kind = ProtoField.uint8("haolink.kind", "Kind", base.DEC, KINDS, 0x03)
fields.no_reply = ProtoField.bool("haolink.no_reply", "No reply", 8, nil, 0x04)
fields.signed = ProtoField.bool("haolink.signed", "Signed (kept for 1.1)", 8, nil, 0x08)
fields.length = ProtoField.uint16("haolink.length", "Payload length")
fields.msg_id = ProtoField.uint16("haolink.msg_id", "Message", base.HEX, MESSAGES)
fields.txn = ProtoField.uint16("haolink.txn", "Txn / event counter")
fields.dst = ProtoField.uint8("haolink.dst", "Destination", base.HEX)
fields.src = ProtoField.uint8("haolink.src", "Source", base.HEX)
fields.status = ProtoField.uint8("haolink.status", "Status", base.DEC, ENUM_STATUS)
fields.reserved = ProtoField.bytes("haolink.reserved", "Reserved")
fields.payload = ProtoField.bytes("haolink.payload", "Payload")
fields.crc = ProtoField.uint32("haolink.crc", "CRC", base.HEX)
fields.crc_ok = ProtoField.bool("haolink.crc_ok", "CRC correct")
fields.junk = ProtoField.bytes("haolink.junk", "Bytes outside a frame")
@FIELDS@
local bad_crc = ProtoExpert.new("haolink.bad_crc", "Wrong CRC", expert.group.CHECKSUM, expert.severity.ERROR)
local bad_header = ProtoExpert.new("haolink.bad_header", "Header fails the receiver checks (Part 1 §8.2)",
                                   expert.group.MALFORMED, expert.severity.ERROR)
haolink.experts = { bad_crc, bad_header }

-- Payload layouts: [msg_id] = { request = {...}, response = {...}, payload = {...} }
local LAYOUTS = {
@LAYOUTS@
}

-- Bit operations for every Lua Wireshark ships with: Lua 5.2 (Ubuntu 24.04) has only the bit32
-- library, Lua 5.4 has only the & ~ >> operators. load() keeps the operators away from a 5.2 parser.
local band, bxor, rshift
if bit32 then
    band, bxor, rshift = bit32.band, bit32.bxor, bit32.rshift
else
    band, bxor, rshift = load([[return function(a, b) return a & b end,
        function(a, b) return a ~ b end, function(a, n) return a >> n end]])()
end

local CRC_TABLE = {}
for index = 0, 255 do
    local value = index
    for _ = 1, 8 do
        if band(value, 1) == 1 then value = bxor(rshift(value, 1), 0xEDB88320) else value = rshift(value, 1) end
    end
    CRC_TABLE[index] = value
end

local function crc32(tvb, offset, len)
    local value = 0xFFFFFFFF
    local bytes = tvb:bytes(offset, len)
    for index = 0, len - 1 do
        value = bxor(rshift(value, 8), CRC_TABLE[band(bxor(value, bytes:get_index(index)), 0xFF)])
    end
    return bxor(value, 0xFFFFFFFF)
end

local function add_payload(tvb, tree, layout, offset, len)
    local stop = offset + len
    for _, field in ipairs(layout) do
        if offset >= stop then return end
        local size = field.size
        if field.kind == "str" then
            local text_len = tvb(offset, 1):uint()
            size = math.min(1 + text_len, stop - offset)
            if size > 1 then tree:add(field.proto, tvb(offset + 1, size - 1)) end
        elseif field.kind == "bytes" then
            size = stop - offset
            tree:add(field.proto, tvb(offset, size))
        else
            if offset + size > stop then return end
            tree:add_le(field.proto, tvb(offset, size))
        end
        offset = offset + size
    end
end

local function is_header_ok(tvb, offset)
    local kind = band(tvb(offset + 3, 1):uint(), 0x03)
    return tvb(offset + 2, 1):uint() == 1 and kind ~= 3
end

-- One frame at offset (whole and in the buffer). Returns its size.
local function add_frame(tvb, pinfo, tree, offset, infos)
    local len = tvb(offset + 4, 2):le_uint()
    local total = len + OVERHEAD
    local flags = tvb(offset + 3, 1):uint()
    local kind = band(flags, 0x03)
    local msg_id = tvb(offset + 6, 2):le_uint()
    local name = MESSAGES[msg_id] or string.format("0x%04x", msg_id)
    local item = tree:add(haolink, tvb(offset, total))
    item:append_text(string.format(", %s %s", name, KINDS[kind]))
    item:add(fields.magic, tvb(offset, 2))
    item:add(fields.version, tvb(offset + 2, 1))
    local flag_item = item:add(fields.flags, tvb(offset + 3, 1))
    flag_item:add(fields.kind, tvb(offset + 3, 1))
    flag_item:add(fields.no_reply, tvb(offset + 3, 1))
    flag_item:add(fields.signed, tvb(offset + 3, 1))
    item:add_le(fields.length, tvb(offset + 4, 2))
    item:add_le(fields.msg_id, tvb(offset + 6, 2))
    item:add_le(fields.txn, tvb(offset + 8, 2))
    item:add(fields.dst, tvb(offset + 10, 1))
    item:add(fields.src, tvb(offset + 11, 1))
    item:add(fields.status, tvb(offset + 12, 1))
    item:add(fields.reserved, tvb(offset + 13, 3))
    if len > 0 then
        local payload_item = item:add(fields.payload, tvb(offset + HEADER_SIZE, len))
        local layout = LAYOUTS[msg_id]
        local part = nil
        if layout then
            if kind == 0 then part = layout.request
            elseif kind == 1 and tvb(offset + 12, 1):uint() == 0 then part = layout.response
            elseif kind == 2 then part = layout.payload end
        end
        if part then add_payload(tvb, payload_item, part, offset + HEADER_SIZE, len) end
    end
    local received = tvb(offset + HEADER_SIZE + len, 4):le_uint()
    item:add_le(fields.crc, tvb(offset + HEADER_SIZE + len, 4))
    local is_crc_ok = crc32(tvb, offset + 2, HEADER_SIZE - 2 + len) == received
    item:add(fields.crc_ok, is_crc_ok)
    if not is_crc_ok then item:add_proto_expert_info(bad_crc) end
    local text = string.format("%s %s txn=%d %02x→%02x", name, KINDS[kind], tvb(offset + 8, 2):le_uint(),
                               tvb(offset + 11, 1):uint(), tvb(offset + 10, 1):uint())
    if kind == 1 then text = text .. " " .. (ENUM_STATUS[tvb(offset + 12, 1):uint()] or "?") end
    if not is_crc_ok then text = text .. " [BAD CRC]" end
    infos[#infos + 1] = text
    return total
end

local function find_magic(tvb, offset)
    local size = tvb:len()
    while offset + 1 < size do
        if tvb(offset, 1):uint() == 0xA5 and tvb(offset + 1, 1):uint() == 0x5A then return offset end
        offset = offset + 1
    end
    if offset < size and tvb(offset, 1):uint() == 0xA5 then return offset end
    return size
end

function haolink.dissector(tvb, pinfo, tree)
    local size = tvb:len()
    local offset = 0
    local infos = {}
    while offset < size do
        local start = find_magic(tvb, offset)
        if start > offset then
            tree:add(fields.junk, tvb(offset, start - offset))
            offset = start
        end
        if offset >= size then break end
        if size - offset < HEADER_SIZE then
            if pinfo.can_desegment > 0 then
                pinfo.desegment_offset = offset
                pinfo.desegment_len = DESEGMENT_ONE_MORE_SEGMENT
                break
            end
            tree:add(fields.junk, tvb(offset, size - offset))
            break
        end
        if not is_header_ok(tvb, offset) then
            local item = tree:add(fields.junk, tvb(offset, 2))
            item:add_proto_expert_info(bad_header)
            offset = offset + 1
        else
            local total = tvb(offset + 4, 2):le_uint() + OVERHEAD
            if size - offset < total then
                if pinfo.can_desegment > 0 then
                    pinfo.desegment_offset = offset
                    pinfo.desegment_len = total - (size - offset)
                    break
                end
                tree:add(fields.junk, tvb(offset, size - offset))
                break
            end
            offset = offset + add_frame(tvb, pinfo, tree, offset, infos)
        end
    end
    if #infos > 0 then
        pinfo.cols.protocol = "HaoLink"
        pinfo.cols.info = table.concat(infos, "; ")
    end
    return size
end

DissectorTable.get("tcp.port"):add(TCP_PORT, haolink)
local encaps = wtap_encaps or wtap
if encaps and encaps.USER0 then
    DissectorTable.get("wtap_encap"):add(encaps.USER0, haolink)
end
"""


def lua_text(text):
    return '"' + str(text).replace("\\", "\\\\").replace('"', '\\"') + '"'


def wireshark_lua(chain):
    """The Wireshark dissector (tools/wireshark/haolink.lua): header, every core message and its fields."""
    core = chain[-1]
    enums = core.get("enum", {})
    enum_lines = []
    for name, enum in enums.items():
        rows = ", ".join(f"[{value['value']}] = {lua_text(value['name'])}" for value in enum["values"])
        enum_lines.append(f"local ENUM_{name.upper()} = {{ {rows} }}")
    messages = core.get("message", [])
    message_rows = [f"    [0x{message['id']:04X}] = {lua_text(message['name'])}," for message in messages]
    field_lines = []
    layout_rows = []
    for message in messages:
        parts = []
        for part in PAYLOADS[message["kind"]]:
            items = []
            for field in message.get(part, []):
                variable = f"f_{upper_snake(message['name']).lower()}_{part}_{field['name']}"
                abbrev = f"haolink.{upper_snake(message['name']).lower()}.{field['name']}"
                type_name = field["type"]
                label = lua_text(field["name"])
                if type_name == "str":
                    declaration = f'ProtoField.string("{abbrev}", {label})'
                    item = f'{{ kind = "str", proto = {variable} }}'
                elif type_name == "bytes" or "[" in type_name:
                    declaration = f'ProtoField.bytes("{abbrev}", {label})'
                    size = field_size(type_name)[0]
                    item = (f'{{ kind = "bytes", proto = {variable} }}' if type_name == "bytes"
                            else f'{{ kind = "fixed", size = {size}, proto = {variable} }}')
                else:
                    lua_type = LUA_FIELD_TYPES[type_name]
                    values = f", base.DEC, ENUM_{field['enum'].upper()}" if field.get("enum") else ""
                    if not values and type_name in ("u16", "u32") and field["name"].endswith(("crc", "id")):
                        values = ", base.HEX"
                    declaration = f'ProtoField.{lua_type}("{abbrev}", {label}{values})'
                    item = f'{{ kind = "fixed", size = {SCALAR_SIZES[type_name]}, proto = {variable} }}'
                field_lines.append(f"local {variable} = {declaration}")
                field_lines.append(f"fields.{variable} = {variable}")
                items.append(item)
            if items:
                parts.append(f"        {part} = {{ " + ", ".join(items) + " },")
        if parts:
            layout_rows.append(f"    [0x{message['id']:04X}] = {{\n" + "\n".join(parts) + "\n    },")
    return (LUA_TEMPLATE.replace("@MESSAGES@", "\n".join(message_rows))
            .replace("@ENUMS@", "\n".join(enum_lines))
            .replace("@FIELDS@", "\n".join(field_lines))
            .replace("@LAYOUTS@", "\n".join(layout_rows)))


# ── Command line ────────────────────────────────────────────────────────────────────────────────

def outputs_for(chain, path, out_dir):
    if chain[-1]["schema"]["kind"] == "core":
        return core_outputs(chain)
    name = chain[-1]["schema"]["name"]
    file_name = f"{name}_messages.h"
    return {out_dir / file_name: c_header(chain, name.upper(), file_name, path.name),
            out_dir / f"{name}_messages.md": reference_markdown(chain, path.name)}


def main(argv=None):
    parser = argparse.ArgumentParser(description="Check a HaoLink schema and generate code and docs from it.")
    parser.add_argument("schema", nargs="?", default=str(CORE_SCHEMA), help="schema file (default: schema/core.toml)")
    parser.add_argument("--out", help="output folder for a module or project (default: next to the schema)")
    parser.add_argument("--check", action="store_true", help="change nothing; exit 1 if a generated file is out of date")
    parser.add_argument("--base", help="an older version of the same schema: check the growth rules against it")
    args = parser.parse_args(argv)
    path = Path(args.schema)
    try:
        chain = load_set(path)
        if args.base:
            check_growth(read_toml(Path(args.base)), chain[-1])
        outputs = outputs_for(chain, path, Path(args.out) if args.out else path.parent)
    except (SchemaError, OSError, tomllib.TOMLDecodeError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    stale = {target: text for target, text in outputs.items()
             if not target.is_file() or target.read_text(encoding="utf-8") != text}
    if args.check:
        for target in stale:
            print(f"out of date: {target} (run python3 tools/haolink_gen.py)", file=sys.stderr)
        return 1 if stale else 0
    for target, text in stale.items():
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")
        print(f"updated {target}")
    print(f"schema CRC 0x{schema_crc(chain):08X}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
