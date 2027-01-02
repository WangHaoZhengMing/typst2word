"""Read-only effective style report for inspect_docx.py."""
from __future__ import annotations

import argparse
import json
import os
import subprocess
import re
import sys
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

from ooxml_binary import resolve_binary
from style_values import DIRECT, W, Styles, paragraph_values, properties, run_values, value
from table_styles import table_context


def _positive(raw):
    index = int(raw)
    if index < 1:
        raise argparse.ArgumentTypeError("indices start at 1")
    return index


def register(sub):
    p = sub.add_parser("effective", help="Explain effective paragraph, text and table properties")
    p.add_argument("docx", type=Path)
    p.add_argument("--engine", choices=("auto", "rust", "python"), default="auto",
                   help="Prefer Rust by default. Use python to inspect without building the Rust tool.")
    p.add_argument("--part", default="document", help="document, header1, footer1, all-hf, footnotes, ...")
    p.add_argument("--paragraph", type=_positive, help="1-based paragraph within the part")
    p.add_argument("--table", type=_positive, help="1-based table within the part, including nested tables")
    p.add_argument("--style", help="Exact paragraph style ID, e.g. Heading1")
    p.add_argument("--grep", help="Match a regular expression against paragraph text across runs")
    p.add_argument("-i", "--ignore-case", action="store_true")
    p.add_argument("--pdf", type=Path, help="Optional corresponding Word PDF for measured fonts and baselines")
    p.add_argument("--only", help="Comma-separated properties, e.g. keepNext,cantSplit or font,spacing")
    p.add_argument("--json", action="store_true", help="Emit all selected paragraphs and runs with sources")
    p.add_argument("--runs", action="store_true", help="In text output show every run, including repetitions")
    p.set_defaults(func=inspect)


def _walk_runs(element):
    """Do not attribute text in a nested text box to its anchoring paragraph."""
    for child in element:
        if child.tag in (W + "del", W + "moveFrom", W + "p"):
            continue
        if child.tag == W + "r":
            yield child
        else:
            yield from _walk_runs(child)


def _run_text(run):
    pieces = []
    for child in run:
        if child.tag == W + "t":
            pieces.append(child.text or "")
        elif child.tag == W + "tab":
            pieces.append("\t")
        elif child.tag in (W + "br", W + "cr"):
            pieces.append("\n")
        elif child.tag == W + "noBreakHyphen":
            pieces.append("\u2011")
    return "".join(pieces)


def _ancestors(node, parents):
    while node in parents:
        node = parents[node]
        yield node


def _paragraphs(root, part, styles, args, pattern):
    parents = {child: node for node in root.iter() for child in node}
    tables = {t: i for i, t in enumerate(root.iter(W + "tbl"), 1)}
    contexts = {}
    for i, p in enumerate(root.iter(W + "p"), 1):
        if args.paragraph and i != args.paragraph:
            continue
        ancestors = list(_ancestors(p, parents))
        if any(n.tag in (W + "del", W + "moveFrom") for n in ancestors):
            continue
        # A floating text box starts a separate story even if anchored in a cell.
        owners = {}
        for node in ancestors:
            if node.tag == W + "txbxContent":
                break
            owners.setdefault(node.tag, node)
            if node.tag == W + "tbl":
                break
        tbl = owners.get(W + "tbl")
        if args.table and tables.get(tbl) != args.table:
            continue
        p_style = value(p.find(f"{W}pPr/{W}pStyle")) or styles.defaults.get("paragraph")
        if args.style and p_style != args.style:
            continue
        runs = [(r, _run_text(r)) for r in _walk_runs(p)]
        text = "".join(t for _, t in runs)
        if pattern is not None and not pattern.search(text):
            continue

        table, table_layers = None, []
        if tbl is not None:
            key = (tbl, owners.get(W + "tr"), owners.get(W + "tc"))
            if key not in contexts:
                contexts[key] = table_context(*key, styles, tables[tbl])
            table, table_layers = contexts[key]

        chain = styles.chain("paragraph", p_style)
        defaults = {k: [("docDefaults", v)] if v is not None else []
                    for k, v in styles.doc_defaults.items()}
        base = defaults["pPr"] + properties(table_layers, "pPr")
        specific = properties(chain + [(DIRECT, p)], "pPr")
        numbering = styles.number_layers(base + specific, p_style)
        p_values = paragraph_values(base + properties(numbering, "pPr") + specific)
        # w:pPr/w:rPr formats the paragraph mark, not every character in the paragraph.
        common = defaults["rPr"] + properties(table_layers + chain, "rPr")
        result = {
            "part": part, "index": i, "text": text, "style": p_style,
            "style_chain": [name for name, _ in chain], "properties": p_values,
            "table": table, "runs": [],
        }
        mark = p.find(f"{W}pPr/{W}rPr")
        if mark is not None or not runs:
            result["paragraph_mark"] = run_values(
                styles, common + ([("direct pPr/rPr", mark)] if mark is not None else []))
        for j, (run, content) in enumerate(runs, 1):
            r_style = value(run.find(f"{W}rPr/{W}rStyle")) or styles.defaults.get("character")
            char_chain = styles.chain("character", r_style)
            layers = common + properties(char_chain + [("direct rPr", run)], "rPr")
            result["runs"].append({
                "index": j, "text": content, "style": r_style,
                "style_chain": [name for name, _ in char_chain],
                "properties": run_values(styles, layers),
            })
        yield result


def _brief(text, length=64):
    text = " ".join(text.split())
    return text if len(text) <= length else text[:length - 1] + "…"


def _describe(key, item):
    extra = ""
    if "theme" in item:
        extra += f", theme={item['theme']}"
    if "alternate" in item:
        extra += f", altName={item['alternate']}"
    if "embedded" in item:
        extra += f", embedded={','.join(item['embedded'])}"
    origin = item["source"]
    if "attribute" in item:
        origin += "/" + item["attribute"]
    if key in ("keepNext", "keepLines", "pageBreakBefore", "cantSplit"):
        for old in reversed(item.get("overrides", [])):
            origin += f" ← {old['value']} @ {old['source']}"
    return f"{key}={item['value']} [{origin}{extra}]"


def _format_properties(props):
    # Identical script faces and sources are common in converter output.
    fields = []
    groups = {}
    for name, item in props.items():
        if not name.startswith("font."):
            fields.append(_describe(name, item))
            continue
        groups.setdefault(_describe("", item), []).append(name[5:])
    fields.extend("font." + "/".join(slots) + desc for desc, slots in groups.items())
    return "  ".join(fields)


def _sample_runs(runs):
    # A Latin font in CJK text can be hidden by many small tracking changes.
    faces, formats = {}, {}
    for run in runs:
        props = run["properties"]
        fonts = tuple(sorted((k, v["value"]) for k, v in props.items() if k.startswith("font.")))
        faces.setdefault(fonts, run)
        formats.setdefault(_format_properties(props), run)
    selected = {}
    for group in (faces, formats):
        for run in group.values():
            selected[run["index"]] = run
            if len(selected) == 3:
                break
        if len(selected) == 3:
            break
    return [selected[i] for i in sorted(selected)]


def _print_report(paragraphs, all_runs):
    last_cell = None
    for p in paragraphs:
        context = " → ".join(p["style_chain"]) or "(no paragraph style)"
        print(f"{p['part']} p{p['index']}  {context}  {_brief(p['text'])!r}")
        table = p["table"]
        if table:
            print(f"  table {table['index']} row {table['row']} cell {table['cell']} column {table['column']}")
            if table != last_cell and table["properties"]:
                print("    " + _format_properties(table["properties"]))
        last_cell = table
        if p["properties"]:
            print("  " + _format_properties(p["properties"]))
        if p.get("paragraph_mark") and (all_runs or not p["runs"]):
            print("  paragraph mark  " + _format_properties(p["paragraph_mark"]))
        displayed = p["runs"] if all_runs else _sample_runs(p["runs"])
        for run in displayed:
            desc = _format_properties(run["properties"])
            print(f"  r{run['index']} {_brief(run['text'], 24)!r}  {desc}")
        if len(displayed) < len(p["runs"]):
            print(f"  {len(p['runs'])} runs total, use --runs for all")
        if "rendered" in p:
            from rendered_styles import format_rendered
            print("  " + format_rendered(p["rendered"]))
    if not paragraphs:
        print("No matching paragraphs.")


def _limit(paragraphs, keys):
    def selected(props):
        return {key: item for key, item in props.items()
                if key in keys or key.partition(".")[0] in keys}

    for p in paragraphs:
        p["properties"] = selected(p["properties"])
        if p["table"]:
            table = p["table"]
            table["properties"] = selected(table["properties"])
        if "paragraph_mark" in p:
            p["paragraph_mark"] = selected(p["paragraph_mark"])
        for run in p["runs"]:
            run["properties"] = selected(run["properties"])
        p["runs"] = [run for run in p["runs"] if run["properties"]]


def _read_report(args, pattern):
    if args.engine != "python":
        try:
            binary = resolve_binary(effective=True)
        except RuntimeError as exc:
            if args.engine == "rust" or os.environ.get("OOXML_TYPST_BIN"):
                raise
            print(f"warning: {exc}\nUsing the Python style reader.", file=sys.stderr)
        else:
            cmd = [str(binary), "effective", str(args.docx.absolute()), "--part", args.part]
            for key in ("paragraph", "table", "style"):
                if getattr(args, key) is not None:
                    cmd.extend(["--" + key, str(getattr(args, key))])
            proc = subprocess.run(cmd, stdin=subprocess.DEVNULL, capture_output=True)
            if proc.returncode:
                reason = proc.stderr.decode("utf-8", errors="replace").strip().removeprefix("error: ")
                raise RuntimeError(reason or f"ooxml-typst effective failed ({proc.returncode})")
            try:
                report = json.loads(proc.stdout)
                paragraphs = report["paragraphs"]
                warnings = report["warnings"]
            except (KeyError, TypeError, ValueError) as exc:
                raise RuntimeError(f"Invalid style report from {binary}: {exc}") from exc
            if pattern is not None:
                paragraphs = [p for p in paragraphs if pattern.search(p["text"])]
            return paragraphs, warnings

    with zipfile.ZipFile(args.docx) as package:
        styles = Styles(package)
        if args.part == "all-hf":
            parts = sorted(n for n in package.namelist() if re.fullmatch(r"word/(header|footer)\d+\.xml", n))
        else:
            parts = ["word/" + args.part.removeprefix("word/").removesuffix(".xml") + ".xml"]
        paragraphs = [p for part in parts for p in _paragraphs(
            ET.fromstring(package.read(part)), part, styles, args, pattern)]
    return paragraphs, styles.warnings


def inspect(args):
    try:
        pattern = re.compile(args.grep, re.I if args.ignore_case else 0) if args.grep else None
    except re.error as e:
        raise RuntimeError(f"Invalid --grep expression: {e}") from e
    paragraphs, warnings = _read_report(args, pattern)
    if args.pdf:
        from rendered_styles import attach_rendered
        attach_rendered(paragraphs, args.pdf, warnings.append)
    if args.only:
        _limit(paragraphs, {k.strip() for k in args.only.split(",")})
    if args.json:
        print(json.dumps({"paragraphs": paragraphs, "warnings": warnings},
                         ensure_ascii=False, indent=2))
    else:
        _print_report(paragraphs, args.runs)
        for warning in warnings:
            print("warning: " + warning, file=sys.stderr)
    return 0
