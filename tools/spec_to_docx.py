"""Build one .docx of the whole HaoLink Specification from spec/*.md (for Google Docs or Word).

Usage: python3 tools/spec_to_docx.py            → build/HaoLink_Specification_v<version>.docx
Needs: python3-markdown, LibreOffice (soffice).
"""
import re
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

import markdown

ROOT = Path(__file__).resolve().parent.parent
PARTS = [  # (file, heading in the combined document)
    ("spec/overview.md", "Part 0 — Overview"),
    ("spec/frame.md", "Part 1 — Frame"),
    ("spec/core-messages.md", "Part 2 — Core Messages"),
    ("spec/evolution.md", "Part 3 — Evolution and Versioning"),
    ("spec/schema-format.md", "Part 4 — Schema Format"),
    ("spec/open-issues.md", "Annex A — Open Issues"),
    ("docs/decisions.md", "Annex B — Design Rationale"),
]
A4_TEXT_WIDTH_TWIPS = 10466  # 210 mm page - 2 × 17 mm margins
CSS = """
body { font-family: Arial; font-size: 10pt; }
h1 { font-family: Arial; font-size: 18pt; color: #1F3864; }
h2 { font-family: Arial; font-size: 13pt; color: #1F3864; }
h3 { font-family: Arial; font-size: 11pt; color: #2F5496; }
table { border-collapse: collapse; width: 100%; }
th, td { border: 1px solid #8EA9C1; padding: 3pt; font-size: 9pt; vertical-align: top; }
th { background: #DCE6F1; }
pre { font-family: 'Roboto Mono'; font-size: 7pt; background: #F3F3F3; }
code { font-family: 'Roboto Mono'; font-size: 9pt; }
"""


def body_of(text: str) -> str:
    """Drop a part's own title, document-control table and change history."""
    lines = text.splitlines()
    lines = lines[1:]  # its "# ..." title
    if lines and not lines[0].strip():
        lines = lines[1:]
    if lines and lines[0].startswith("| Document |"):
        while lines and lines[0].startswith("|"):
            lines = lines[1:]
    text = "\n".join(lines)
    return re.split(r"^## (?:\d+\. )?Change history\s*$", text, flags=re.M)[0].strip()


def blank_line_before_lists(text: str) -> str:
    """Python-Markdown needs a blank line before a list that follows a paragraph line."""
    out, in_code = [], False
    for line in text.splitlines():
        if line.startswith("```"):
            in_code = not in_code
        is_item = bool(re.match(r"(\d+\.|-) ", line))
        if not in_code and is_item and out and out[-1].strip() and not re.match(r"(\d+\.|-) |\s", out[-1]):
            out.append("")
        out.append(line)
    return "\n".join(out)


def history_and_version() -> tuple[str, str]:
    text = (ROOT / "spec/overview.md").read_text(encoding="utf-8")
    version = re.search(r"\| Document version \| ([0-9.]+)", text).group(1)
    history = re.search(r"^## (?:\d+\. )?Change history\s*\n(.*)", text, flags=re.M | re.S).group(1).strip()
    return version, history


def build_markdown(version: str, history: str) -> str:
    front = f"""<h1 style="font-family: Arial; font-size:26pt; color:#1F3864;">HaoLink Specification</h1>

**Protocol version 1 · Document version {version} (draft)**

| Item | Value |
|---|---|
| Document | HLS — HaoLink Specification |
| Protocol version | 1 |
| Document version | {version} (draft) |
| Author | Hao Tran |
| Status | Draft. Becomes 1.0 when frozen |
| License | Apache-2.0 |

The document has five parts and three annexes:

| Part | Content | Kind |
|---|---|---|
| Part 0 — Overview | Purpose, conventions, terms, how it works, conformance, security | Normative §3, §4, §8; rest informative |
| Part 1 — Frame | Frame layout, integrity, receiving, exchange rules, transports | Normative |
| Part 2 — Core Messages | Message ids, data types, core messages | Normative |
| Part 3 — Evolution and Versioning | How messages and the frame may change | Normative |
| Part 4 — Schema Format | The TOML schema: single source of ids, fields and codes | Normative |
| Annex A — Open Issues | Proposed changes not yet decided | Informative |
| Annex B — Design Rationale | Why each choice was made | Informative |
| Annex C — Change History | Document versions | Informative |
"""
    chunks = [front]
    for file, heading in PARTS:
        text = body_of((ROOT / file).read_text(encoding="utf-8"))
        chunks.append(f'<h1 style="page-break-before: always;">{heading}</h1>\n\n{text}')
    chunks.append(f'<h1 style="page-break-before: always;">Annex C — Change History</h1>\n\n{history}')
    return blank_line_before_lists("\n\n".join(chunks))


CELL_BORDERS = "".join(f'<w:{side} w:val="single" w:sz="4" w:space="0" w:color="8EA9C1"/>'
                       for side in ("top", "left", "bottom", "right"))
HEADER_SHADING = '<w:shd w:val="clear" w:color="auto" w:fill="DCE6F1"/>'


def fix_table(table: str) -> str:
    """Borders on every cell, header colour on the cell (not the paragraph), full text width in twips
    (Google Docs mishandles percentage widths)."""
    table = re.sub(r'<w:shd w:fill="DCE6F1" w:val="clear"/>', "", table)
    table = re.sub(r"(<w:tr><w:trPr><w:tblHeader [^>]*/></w:trPr>.*?</w:tr>)",
                   lambda row: row.group(1).replace("<w:tcBorders></w:tcBorders>",
                                                    f"<w:tcBorders>{CELL_BORDERS}</w:tcBorders>{HEADER_SHADING}"),
                   table, flags=re.S)
    table = table.replace("<w:tcBorders></w:tcBorders>", f"<w:tcBorders>{CELL_BORDERS}</w:tcBorders>")
    columns = [int(width) for width in re.findall(r'<w:gridCol w:w="(\d+)"/>', table)]
    scale = A4_TEXT_WIDTH_TWIPS / sum(columns) if columns else 1
    if scale > 1:
        table = re.sub(r'(<w:gridCol w:w="|<w:tcW w:w=")(\d+)"',
                       lambda width: f'{width.group(1)}{round(int(width.group(2)) * scale)}"', table)
        table = re.sub(r'<w:tblW w:w="\d+" w:type="(dxa|pct)"/>', f'<w:tblW w:w="{A4_TEXT_WIDTH_TWIPS}" w:type="dxa"/>',
                       table)
    return table


def fix_docx(path: Path) -> None:
    """Fix the tables and set A4 with 17 mm margins."""
    with zipfile.ZipFile(path) as source:
        files = {name: source.read(name) for name in source.namelist()}
    xml = files["word/document.xml"].decode("utf-8")
    xml = re.sub(r"<w:tbl>.*?</w:tbl>", lambda table: fix_table(table.group(0)), xml, flags=re.S)
    # code blocks: the inline-code run style (9 pt) overrides the block's 7 pt and makes diagrams wrap
    xml = re.sub(r'<w:p><w:pPr><w:pStyle w:val="PreformattedText"/>.*?</w:p>',
                 lambda block: block.group(0).replace('<w:rStyle w:val="SourceText"/>', ""), xml, flags=re.S)
    xml = re.sub(r"<w:pgSz[^>]*/>", '<w:pgSz w:w="11906" w:h="16838"/>', xml)
    xml = re.sub(r"<w:pgMar[^>]*/>",
                 '<w:pgMar w:top="964" w:right="964" w:bottom="964" w:left="964" w:header="567" w:footer="567" w:gutter="0"/>',
                 xml)
    files["word/document.xml"] = xml.encode("utf-8")
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as target:
        for name, data in files.items():
            if not name.endswith("/"):
                target.writestr(name, data)


def main() -> int:
    version, history = history_and_version()
    html_body = markdown.markdown(build_markdown(version, history), extensions=["tables", "fenced_code", "sane_lists"])
    html = f'<!doctype html><html><head><meta charset="utf-8"><title>HaoLink Specification</title>' \
           f"<style>{CSS}</style></head><body>{html_body}</body></html>"
    out_dir = ROOT / "build"
    out_dir.mkdir(exist_ok=True)
    name = f"HaoLink_Specification_v{version}"
    with tempfile.TemporaryDirectory() as work:
        html_path = Path(work) / f"{name}.html"
        html_path.write_text(html, encoding="utf-8")
        subprocess.run(["soffice", "--headless", "--infilter=HTML (StarWriter)",
                        "--convert-to", "docx:MS Word 2007 XML", "--outdir", str(out_dir), str(html_path)],
                       check=True, capture_output=True)
    docx = out_dir / f"{name}.docx"
    fix_docx(docx)
    print(docx)
    return 0


if __name__ == "__main__":
    sys.exit(main())
