#!/usr/bin/env python3
"""Inspect OOXML layout inside .docx files using the bundled ooxml-typst binary."""

from __future__ import annotations

import argparse
import difflib
import re
import subprocess
import sys
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

SKILL_DIR = Path(__file__).resolve().parent.parent
BIN_PATH = SKILL_DIR / "bin" / "ooxml-typst"

W_NS = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
R_NS = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
WP_NS = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
A_NS = "http://schemas.openxmlformats.org/drawingml/2006/main"
PIC_NS = "http://schemas.openxmlformats.org/drawingml/2006/picture"
M_NS = "http://schemas.openxmlformats.org/officeDocument/2006/math"
WPS_NS = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape"
V_NS = "urn:schemas-microsoft-com:vml"
MC_NS = "http://schemas.openxmlformats.org/markup-compatibility/2006"

WRAP_NS_DECLS = " ".join(
    [
        f'xmlns:w="{W_NS}"',
        f'xmlns:r="{R_NS}"',
        f'xmlns:wp="{WP_NS}"',
        f'xmlns:a="{A_NS}"',
        f'xmlns:pic="{PIC_NS}"',
        f'xmlns:m="{M_NS}"',
        f'xmlns:wps="{WPS_NS}"',
        f'xmlns:v="{V_NS}"',
        f'xmlns:mc="{MC_NS}"',
    ]
)

RAW_XML_EXPR_RE = re.compile(r'#xml\((["\'])((?:\\.|(?!\1).)*)\1\)')


def emu_to_pt(val: str | None) -> str:
    if not val:
        return "?"
    try:
        return f"{int(val) / 12700.0:.1f}pt"
    except ValueError:
        return val


def dxa_to_pt(val: str | None) -> str:
    if not val:
        return "?"
    try:
        return f"{int(val) / 20.0:.1f}pt"
    except ValueError:
        return val


def normalize_part_name(part: str) -> str:
    if part.startswith("word/"):
        return part
    if part.endswith(".xml"):
        return f"word/{part}"
    return f"word/{part}.xml"


def wrap_hdr_ftr_as_document(xml_bytes: bytes) -> bytes:
    """Wrap <w:hdr>/<w:ftr> children inside a minimal <w:document><w:body> for ooxml-typst."""
    text = xml_bytes.decode("utf-8", errors="replace")
    m = re.search(r"<(?:\w+:)?(hdr|ftr)\b([^>]*)>", text)
    if not m:
        return xml_bytes
    tag = m.group(1)
    attrs = m.group(2)
    start_inner = m.end()
    end_idx = text.rfind(f"</w:{tag}>")
    if end_idx == -1:
        end_idx = text.rfind(f"</{tag}>")
    if end_idx == -1 or end_idx < start_inner:
        return xml_bytes
    inner = text[start_inner:end_idx]
    xmlns_attrs = " ".join(re.findall(r'xmlns(?::\w+)?="[^"]*"', attrs))
    if not xmlns_attrs:
        xmlns_attrs = WRAP_NS_DECLS
    wrapped = f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {xmlns_attrs}><w:body>{inner}</w:body></w:document>'
    return wrapped.encode("utf-8")


def run_xml2dsl(xml_bytes: bytes, no_sugar: bool = False, hex_colors: bool = False) -> str:
    if not BIN_PATH.exists():
        raise FileNotFoundError(f"Bundled binary not found: {BIN_PATH}")
    cmd = [str(BIN_PATH), "xml2dsl"]
    if no_sugar:
        cmd.append("--no-sugar")
    if hex_colors:
        cmd.append("--hex-colors")
    cmd.append("-")
    proc = subprocess.run(cmd, input=xml_bytes, capture_output=True, check=False)
    if proc.returncode != 0:
        err = proc.stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"ooxml-typst xml2dsl failed ({proc.returncode}): {err}")
    return proc.stdout.decode("utf-8", errors="replace")


def unescape_quoted(s: str, quote: str) -> str:
    out: list[str] = []
    i = 0
    n = len(s)
    while i < n:
        ch = s[i]
        if ch == "\\" and i + 1 < n:
            nxt = s[i + 1]
            if nxt in (quote, "\\"):
                out.append(nxt)
                i += 2
                continue
            if nxt == "n":
                out.append("\n")
                i += 2
                continue
            if nxt == "t":
                out.append("\t")
                i += 2
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def parse_fragment(raw_xml: str) -> ET.Element | None:
    try:
        wrapper = ET.fromstring(f"<_wrap {WRAP_NS_DECLS}>{raw_xml}</_wrap>")
        return next(iter(wrapper), None)
    except ET.ParseError:
        return None


def summarize_text(el: ET.Element, limit: int = 60) -> str:
    txt = " ".join("".join(el.itertext()).split())
    if len(txt) > limit:
        txt = txt[: limit - 1] + "…"
    return txt.replace('"', '\\"')


def summarize_drawing(el: ET.Element) -> str:
    anchor = el.find(f"{{{WP_NS}}}anchor")
    inline = el.find(f"{{{WP_NS}}}inline")
    box = anchor if anchor is not None else inline
    kind = "anchor" if anchor is not None else ("inline" if inline is not None else "drawing")
    parts: list[str] = [kind]
    if box is not None:
        if anchor is not None:
            parts.append(f"behind={anchor.get('behindDoc', '?')}")
            pos_h = anchor.find(f"{{{WP_NS}}}positionH")
            pos_v = anchor.find(f"{{{WP_NS}}}positionV")
            rel_h = pos_h.get("relativeFrom", "?") if pos_h is not None else "?"
            rel_v = pos_v.get("relativeFrom", "?") if pos_v is not None else "?"
            off_h = pos_h.findtext(f"{{{WP_NS}}}posOffset") if pos_h is not None else None
            off_v = pos_v.findtext(f"{{{WP_NS}}}posOffset") if pos_v is not None else None
            if off_h is not None or off_v is not None:
                parts.append(f"rel=({rel_h},{rel_v})")
                parts.append(f"pos=({emu_to_pt(off_h)},{emu_to_pt(off_v)})")
            else:
                parts.append(f"rel=({rel_h},{rel_v})")
        ext = box.find(f"{{{WP_NS}}}extent")
        if ext is not None:
            parts.append(f"size=({emu_to_pt(ext.get('cx'))},{emu_to_pt(ext.get('cy'))})")
        doc_pr = box.find(f"{{{WP_NS}}}docPr")
        if doc_pr is not None:
            name = doc_pr.get("name")
            if name:
                parts.append(f'name="{name}"')
    tbl_count = len(el.findall(f".//{{{W_NS}}}tbl"))
    if tbl_count:
        parts.append(f"tables={tbl_count}")
    txt = summarize_text(el)
    if txt:
        parts.append(f'text="{txt}"')
    return f"#drawing(/* {' '.join(parts)} */)"


def collapse_raw_xml_expr(match: re.Match[str]) -> str:
    quote, escaped = match.groups()
    raw_xml = unescape_quoted(escaped, quote)
    el = parse_fragment(raw_xml)
    if el is None:
        if len(match.group(0)) > 240:
            return f"#xml_summary(/* len={len(raw_xml)} chars */)"
        return match.group(0)
    local_tag = el.tag.split("}")[-1]
    if local_tag == "drawing":
        return summarize_drawing(el)
    if local_tag in ("oMath", "oMathPara"):
        txt = summarize_text(el, 80)
        return f'#omath(/* "{txt}" */)'
    if len(match.group(0)) > 240:
        txt = summarize_text(el, 60)
        info = f"<{local_tag}> len={len(raw_xml)}"
        if txt:
            info += f' text="{txt}"'
        return f"#xml_summary(/* {info} */)"
    return match.group(0)


def collapse_raw_xml_lines(dsl_text: str) -> str:
    return RAW_XML_EXPR_RE.sub(collapse_raw_xml_expr, dsl_text)


def dump_part_dsl(
    docx_path: Path,
    part: str,
    full_raw: bool = False,
    no_sugar: bool = False,
    hex_colors: bool = False,
) -> str:
    with zipfile.ZipFile(docx_path) as z:
        if part == "all-hf":
            names = sorted(
                n
                for n in z.namelist()
                if re.match(r"^word/(header|footer)\d+\.xml$", n)
            )
            if not names:
                return "// No header/footer parts found.\n"
            chunks: list[str] = []
            for name in names:
                xml_bytes = wrap_hdr_ftr_as_document(z.read(name))
                dsl = run_xml2dsl(xml_bytes, no_sugar=no_sugar, hex_colors=hex_colors)
                if not full_raw:
                    dsl = collapse_raw_xml_lines(dsl)
                chunks.append(f"// === {name} ===\n{dsl}")
            return "\n".join(chunks)

        zip_name = normalize_part_name(part)
        if zip_name not in z.namelist():
            avail = sorted(n for n in z.namelist() if n.startswith("word/") and n.endswith(".xml"))
            raise KeyError(f"Part '{zip_name}' not found in {docx_path}. Available: {avail}")
        xml_bytes = z.read(zip_name)
        if re.match(r"^word/(header|footer)\d+\.xml$", zip_name):
            xml_bytes = wrap_hdr_ftr_as_document(xml_bytes)
        dsl = run_xml2dsl(xml_bytes, no_sugar=no_sugar, hex_colors=hex_colors)
        if not full_raw:
            dsl = collapse_raw_xml_lines(dsl)
        return dsl


def filter_grep(dsl_text: str, pattern: str, context: int, ignore_case: bool) -> str:
    flags = re.IGNORECASE if ignore_case else 0
    try:
        rx = re.compile(pattern, flags)
    except re.error:
        rx = re.compile(re.escape(pattern), flags)
    lines = dsl_text.splitlines()
    hits = [i for i, line in enumerate(lines) if rx.search(line)]
    if not hits:
        return f"// No matches for {pattern!r}\n"
    ranges: list[tuple[int, int]] = []
    for idx in hits:
        lo = max(0, idx - context)
        hi = min(len(lines) - 1, idx + context)
        if ranges and lo <= ranges[-1][1] + 1:
            ranges[-1] = (ranges[-1][0], max(ranges[-1][1], hi))
        else:
            ranges.append((lo, hi))
    hit_set = set(hits)
    out: list[str] = []
    for ri, (lo, hi) in enumerate(ranges):
        if ri > 0:
            out.append("--")
        for i in range(lo, hi + 1):
            mark = ">" if i in hit_set else " "
            out.append(f"{mark} L{i + 1:04d}: {lines[i]}")
    return "\n".join(out) + "\n"


def cmd_parts(args: argparse.Namespace) -> int:
    with zipfile.ZipFile(args.docx) as z:
        for info in sorted(z.infolist(), key=lambda x: x.filename):
            if info.filename.endswith(".xml") or info.filename.endswith(".rels"):
                print(f"{info.file_size:9d}  {info.filename}")
    return 0


def cmd_sections(args: argparse.Namespace) -> int:
    with zipfile.ZipFile(args.docx) as z:
        doc = ET.fromstring(z.read("word/document.xml"))
        rmap: dict[str, str] = {}
        if "word/_rels/document.xml.rels" in z.namelist():
            rels = ET.fromstring(z.read("word/_rels/document.xml.rels"))
            rmap = {el.get("Id", ""): el.get("Target", "") for el in rels}
        sect_prs = doc.findall(f".//{{{W_NS}}}sectPr")
        print(f"Total sections: {len(sect_prs)}")
        for idx, sp in enumerate(sect_prs):
            stype = sp.find(f"{{{W_NS}}}type")
            type_val = stype.get(f"{{{W_NS}}}val") if stype is not None else "nextPage(default)"
            pg_sz = sp.find(f"{{{W_NS}}}pgSz")
            sz_str = ""
            if pg_sz is not None:
                w = dxa_to_pt(pg_sz.get(f"{{{W_NS}}}w"))
                h = dxa_to_pt(pg_sz.get(f"{{{W_NS}}}h"))
                orient = pg_sz.get(f"{{{W_NS}}}orient", "portrait")
                sz_str = f"{w}x{h}({orient})"
            pg_mar = sp.find(f"{{{W_NS}}}pgMar")
            mar_str = ""
            if pg_mar is not None:
                mar_str = (
                    f"T={dxa_to_pt(pg_mar.get(f'{{{W_NS}}}top'))} "
                    f"R={dxa_to_pt(pg_mar.get(f'{{{W_NS}}}right'))} "
                    f"B={dxa_to_pt(pg_mar.get(f'{{{W_NS}}}bottom'))} "
                    f"L={dxa_to_pt(pg_mar.get(f'{{{W_NS}}}left'))} "
                    f"H={dxa_to_pt(pg_mar.get(f'{{{W_NS}}}header'))} "
                    f"F={dxa_to_pt(pg_mar.get(f'{{{W_NS}}}footer'))}"
                )
            pg_num = sp.find(f"{{{W_NS}}}pgNumType")
            num_str = ""
            if pg_num is not None:
                fmt = pg_num.get(f"{{{W_NS}}}fmt", "?")
                start = pg_num.get(f"{{{W_NS}}}start")
                num_str = f"fmt={fmt}" + (f" start={start}" if start is not None else "")
            title_pg = sp.find(f"{{{W_NS}}}titlePg") is not None
            print(f"\n[sect {idx}] type={type_val} titlePg={title_pg} size={sz_str}")
            if mar_str:
                print(f"  margins: {mar_str}")
            if num_str:
                print(f"  pgNum:   {num_str}")
            for ref_tag, label in [("headerReference", "hdr"), ("footerReference", "ftr")]:
                for ref in sp.findall(f"{{{W_NS}}}{ref_tag}"):
                    rtype = ref.get(f"{{{W_NS}}}type", "default")
                    rid = ref.get(f"{{{R_NS}}}id", "")
                    target = rmap.get(rid, "")
                    part_path = target if target.startswith("word/") else f"word/{target}"
                    preview = ""
                    if part_path in z.namelist():
                        part_xml = ET.fromstring(z.read(part_path))
                        preview = summarize_text(part_xml, 80)
                    print(f'  {label}[{rtype}] -> {part_path}: "{preview}"')
    return 0


def cmd_dump(args: argparse.Namespace) -> int:
    dsl = dump_part_dsl(
        args.docx,
        args.part,
        full_raw=args.full_raw,
        no_sugar=args.no_sugar,
        hex_colors=args.hex_colors,
    )
    if args.grep:
        dsl = filter_grep(dsl, args.grep, args.context, args.ignore_case)
    if args.output:
        args.output.write_text(dsl, encoding="utf-8")
        print(f"Wrote {len(dsl)} bytes ({dsl.count(chr(10))} lines) -> {args.output}")
    else:
        sys.stdout.write(dsl)
    return 0


def cmd_diff(args: argparse.Namespace) -> int:
    old_dsl = dump_part_dsl(
        args.old_docx,
        args.part,
        full_raw=args.full_raw,
        no_sugar=args.no_sugar,
        hex_colors=args.hex_colors,
    )
    new_dsl = dump_part_dsl(
        args.new_docx,
        args.part,
        full_raw=args.full_raw,
        no_sugar=args.no_sugar,
        hex_colors=args.hex_colors,
    )
    diff_lines = list(
        difflib.unified_diff(
            old_dsl.splitlines(keepends=True),
            new_dsl.splitlines(keepends=True),
            fromfile=f"{args.old_docx}:{args.part}",
            tofile=f"{args.new_docx}:{args.part}",
            n=args.context,
        )
    )
    if not diff_lines:
        print("// No differences.")
    else:
        sys.stdout.writelines(diff_lines)
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Inspect .docx OOXML as readable Typst-like DSL")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_parts = sub.add_parser("parts", help="List XML parts inside a .docx")
    p_parts.add_argument("docx", type=Path)
    p_parts.set_defaults(func=cmd_parts)

    p_sec = sub.add_parser("sections", help="Summarize all OOXML sections, page numbers, headers/footers")
    p_sec.add_argument("docx", type=Path)
    p_sec.set_defaults(func=cmd_sections)

    p_dump = sub.add_parser("dump", help="Convert a .docx XML part into Typst-like DSL")
    p_dump.add_argument("docx", type=Path)
    p_dump.add_argument("--part", default="document", help="Part name (default: document; supports header1, footer1, all-hf, ...)")
    p_dump.add_argument("--grep", help="Filter DSL output around regex/substring matches")
    p_dump.add_argument("-i", "--ignore-case", action="store_true", help="Case-insensitive --grep")
    p_dump.add_argument("-C", "--context", type=int, default=3, help="Context lines around --grep matches (default: 3)")
    p_dump.add_argument("--full-raw", action="store_true", help="Keep full #xml(...) raw DrawingML/OMML without summarizing")
    p_dump.add_argument("--no-sugar", action="store_true", help="Disable DSL syntactic sugar")
    p_dump.add_argument("--hex-colors", action="store_true", help="Emit hex colors instead of named colors")
    p_dump.add_argument("-o", "--output", type=Path, help="Write DSL output to file")
    p_dump.set_defaults(func=cmd_dump)

    p_diff = sub.add_parser("diff", help="Semantic DSL diff between two .docx files")
    p_diff.add_argument("old_docx", type=Path)
    p_diff.add_argument("new_docx", type=Path)
    p_diff.add_argument("--part", default="document", help="Part name (default: document, or all-hf)")
    p_diff.add_argument("-C", "--context", type=int, default=3, help="Diff context lines (default: 3)")
    p_diff.add_argument("--full-raw", action="store_true", help="Keep full #xml(...) lines in diff")
    p_diff.add_argument("--no-sugar", action="store_true", help="Disable DSL syntactic sugar")
    p_diff.add_argument("--hex-colors", action="store_true", help="Emit hex colors instead of named colors")
    p_diff.set_defaults(func=cmd_diff)

    args = parser.parse_args()
    try:
        return args.func(args)
    except BrokenPipeError:
        return 0
    except (KeyError, FileNotFoundError, RuntimeError, zipfile.BadZipFile) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
