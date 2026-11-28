"""Tests for tools/haolink_gen.py. Run: python3 -m unittest discover -s tools"""
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

import haolink_gen as gen

DEMO = gen.ROOT / "examples" / "demo_project" / "demo.toml"
C_FLAGS = ["-std=c99", "-Wall", "-Wextra", "-Wpedantic", "-Werror", "-fsyntax-only"]


class SchemaTest(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.folder)
        self.demo_text = DEMO.read_text(encoding="utf-8")

    def write(self, text, name="demo.toml"):
        path = self.folder / name
        path.write_text(text, encoding="utf-8")
        return path

    def assert_bad(self, text, words):
        with self.assertRaises(gen.SchemaError) as caught:
            gen.load_set(self.write(text))
        self.assertIn(words, str(caught.exception))

    def compile_header(self, header, prefix):
        """Compile a file that includes the header and expands its message list, with the project's C flags."""
        compiler = shutil.which("cc") or shutil.which("gcc")
        if compiler is None:
            self.skipTest("no C compiler")
        source = self.folder / "use_header.c"
        source.write_text(f'#include "{header.name}"\n'
                          "#define COUNT_ONE(NAME, ID, IS_EVENT, IS_BROADCAST_OK, IS_REPEAT_SAFE, MIN_LEN) + 1\n"
                          f"int message_count(void) {{ return 0 {prefix}_MESSAGE_LIST(COUNT_ONE); }}\n",
                          encoding="utf-8")
        result = subprocess.run([compiler, *C_FLAGS, "-I", str(header.parent), str(source)],
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)

    # ── the repo itself ──

    def test_core_outputs_are_up_to_date(self):
        self.assertEqual(gen.main(["--check"]), 0, "run python3 tools/haolink_gen.py")

    def test_core_header_compiles_as_c99(self):
        self.compile_header(gen.CORE_HEADER, "HAO_LINK")

    def test_demo_project_generates_and_compiles(self):
        self.assertEqual(gen.main([str(DEMO), "--out", str(self.folder)]), 0)
        header = self.folder / "demo_messages.h"
        text = header.read_text(encoding="utf-8")
        self.assertIn("#define DEMO_MSG_MOTOR_MOVE 0x1000U", text)
        self.assertIn("X(MOTOR_MOVE, 0x1000U, 0, 0, 0, 5U)", text)  # speed_sps is added: not in min_len
        self.assertIn("### MotorMove (`0x1000`)", (self.folder / "demo_messages.md").read_text(encoding="utf-8"))
        self.compile_header(header, "DEMO")

    # ── rules a schema must follow ──

    def test_unknown_key_is_refused(self):
        self.assert_bad(self.demo_text.replace("repeat_safe = false", "repeat_sfe = false"), "unknown key")

    def test_id_outside_the_project_range_is_refused(self):
        self.assert_bad(self.demo_text.replace("id = 0x1001", "id = 0x0050"), "id must be unique and in 0x1000-0xFFFF")

    def test_duplicate_id_is_refused(self):
        self.assert_bad(self.demo_text.replace("id = 0x1001", "id = 0x1000"), "id must be unique")

    def test_bytes_must_be_last(self):
        self.assert_bad(self.demo_text.replace('type = "i32", doc = "Position now"', 'type = "bytes", doc = "x"')
                        .replace('{ name = "state", type = "u8", enum = "axis_state" }',
                                 '{ name = "rest", type = "bytes" },\n  { name = "state", type = "u8", enum = "axis_state" }'),
                        "bytes is allowed only as the last field")

    def test_event_has_no_repeat_safe(self):
        self.assert_bad(self.demo_text.replace('kind = "event"', 'kind = "event"\nrepeat_safe = true'), "an event has no")

    def test_enum_type_must_match_field(self):
        self.assert_bad(self.demo_text.replace('{ name = "state", type = "u8"', '{ name = "state", type = "u16"'),
                        "enum 'axis_state' is unknown or not of type u16")

    def test_first_version_field_cannot_follow_added_one(self):
        self.assert_bad(self.demo_text.replace("speed_sps\", type = \"u32\", added = true, doc = \"Speed in steps per "
                                               "second; `0` = default speed\" },",
                                               "speed_sps\", type = \"u32\", added = true },\n  { name = \"late\", "
                                               "type = \"u8\" },"), "cannot follow an added one")

    def test_core_names_cannot_be_reused(self):
        self.assert_bad(self.demo_text.replace('name = "AxisStatus"', 'name = "Ping"'), "name must be CamelCase and unique")

    # ── growth rules against an older version (Part 3 §2) ──

    def grow(self, new_text):
        base = self.write(self.demo_text, "base.toml")
        new = self.write(new_text)
        return gen.main([str(new), "--base", str(base), "--out", str(self.folder)])

    def test_growth_allows_an_added_field_at_the_end(self):
        added = self.demo_text.replace('doc = "Position now" },',
                                       'doc = "Position now" },\n  { name = "current_ma", type = "u16", added = true },')
        self.assertEqual(self.grow(added), 0)

    def test_growth_refuses_a_new_field_without_added(self):
        self.assertEqual(self.grow(self.demo_text.replace(
            'doc = "Position now" },', 'doc = "Position now" },\n  { name = "current_ma", type = "u16" },')), 1)

    def test_growth_refuses_a_changed_repeat_safe_mark(self):
        self.assertEqual(self.grow(self.demo_text.replace("repeat_safe = false", "repeat_safe = true")), 1)

    def test_growth_refuses_a_changed_field_type(self):
        self.assertEqual(self.grow(self.demo_text.replace('"target_steps", type = "i32"', '"target_steps", type = "i64"')), 1)

    def test_growth_refuses_a_removed_message(self):
        self.assertEqual(self.grow(self.demo_text.split("[[message]]\nid = 0x1001")[0]), 1)

    # ── schema CRC (Part 4 §6) ──

    def test_crc_ignores_doc_text_but_not_ids(self):
        crc = gen.schema_crc(gen.load_set(self.write(self.demo_text)))
        doc_changed = self.demo_text.replace("Position now", "Where the axis is")
        id_changed = self.demo_text.replace("id = 0x1001", "id = 0x1002")
        self.assertEqual(gen.schema_crc(gen.load_set(self.write(doc_changed))), crc)
        self.assertNotEqual(gen.schema_crc(gen.load_set(self.write(id_changed))), crc)


if __name__ == "__main__":
    unittest.main()
