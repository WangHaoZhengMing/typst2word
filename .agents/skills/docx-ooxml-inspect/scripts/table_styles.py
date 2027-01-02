"""Resolve Word table styles and expose the source of each layout property.

Grid widths are nominal. A preferred tcW can differ from the grid even for a
fixed layout. Only a renderer can determine final widths and pagination.
"""
from __future__ import annotations

from style_values import W, DEFAULT, assign, on as _on, value as _attr

_LOOK = {"firstRow": 0x20, "lastRow": 0x40, "firstColumn": 0x80,
         "lastColumn": 0x100, "noHBand": 0x200, "noVBand": 0x400}
# Low to high precedence. A base style's firstRow still outranks a derived
# style's whole-table formatting, so iterate conditions before styles.
_ORDER = ("wholeTable", "band1Vert", "band2Vert", "band1Horz", "band2Horz",
          "firstCol", "lastCol", "firstRow", "lastRow",
          "nwCell", "neCell", "swCell", "seCell")


def _count(node, key, default, styles):
    val = _attr(node.find(W + key))
    if val is None:
        return default
    try:
        if int(val) >= default:
            return int(val)
    except ValueError:
        pass
    styles.warn(f"Invalid {key.split('}')[-1]} {val!r}, using {default}")
    return default


def _width(node):
    kind, raw = _attr(node, "type", "dxa"), _attr(node, "w")
    if kind in ("auto", "nil"):
        return kind
    if raw is None:
        return None
    try:
        if kind == "pct":
            return f"{int(raw) / 50:g}%"
        if kind == "dxa":
            return f"{int(raw) / 20:g}pt"
    except ValueError:
        pass  # Strict OOXML also accepts unit-bearing measurements such as 5pt.
    return raw


def _members(node, tag):
    """Include content controls but never descend into another table."""
    for child in node:
        if child.tag == W + tag:
            yield child
        elif child.tag in (W + "sdt", W + "sdtContent", W + "customXml",
                           W + "ins", W + "moveTo"):
            yield from _members(child, tag)


def _conditions(tbl, chain, row, nrows, col, end, ncols, styles):
    flags = dict.fromkeys(_LOOK, False)
    sizes = {"Row": 1, "Col": 1}
    for node in [style for _, style in chain] + [tbl]:
        pr = node.find(W + "tblPr")
        if pr is None:
            continue
        look = pr.find(W + "tblLook")
        mask = _attr(look)
        if mask is not None:
            try:
                flags = {k: bool(int(mask, 16) & bit) for k, bit in _LOOK.items()}
            except ValueError:
                styles.warn(f"Invalid tblLook mask {mask!r}")
        for key in flags:
            if _attr(look, key) is not None:
                flags[key] = _on(_attr(look, key))
        for axis in sizes:
            tag = "tblStyle" + axis + "BandSize"
            if pr.find(W + tag) is not None:
                sizes[axis] = _count(pr, tag, 1, styles)

    active = {"wholeTable"}
    for pos, last, n, axis, key, direction in (
        (row, row, nrows, "Row", "Row", "Horz"),
        (col, end, ncols, "Col", "Column", "Vert"),
    ):
        if pos is None:
            continue
        first = flags["first" + key]
        if pos == 1 and first:
            active.add("first" + axis)
        if last == n and flags["last" + key]:
            active.add("last" + axis)
        if not flags["no" + direction[0] + "Band"]:
            offset = pos - 1 - int(first)
            if offset >= 0 and "last" + axis not in active:
                active.add(f"band{1 + offset // sizes[axis] % 2}{direction}")
    for r, v in (("firstRow", "n"), ("lastRow", "s")):
        for c, h in (("firstCol", "w"), ("lastCol", "e")):
            if r in active and c in active:
                active.add(v + h + "Cell")
    return [key for key in _ORDER if key in active]


def _properties(node, source, put):
    if node is None:
        return
    for item in node:
        tag = item.tag.removeprefix(W)
        if tag in ("cantSplit", "tblHeader", "noWrap", "tcFitText", "hideMark", "bidiVisual"):
            put(tag, str(_on(_attr(item, default="true"))).lower(), source)
        elif tag == "trHeight":
            raw = _attr(item)
            rule = _attr(item, "hRule", "auto")
            height = f"{int(raw)/20:g}pt" if raw and raw.isdigit() else raw
            put("rowHeight", f"{rule} {height}" if height else rule, source)
        elif tag in ("tcMar", "tblCellMar"):
            for side in item:
                put("margin." + side.tag.removeprefix(W), _width(side), source + "/" + tag)
        elif tag in ("tblW", "tcW", "tblCellSpacing", "tblInd"):
            key = {"tblW": "tableWidth", "tcW": "cellWidth"}.get(tag, tag)
            put(key, _width(item), source)
        elif tag == "tblLayout":
            put("tableLayout", _attr(item, "type"), source)
        elif tag in ("vAlign", "textDirection", "jc", "gridSpan"):
            put(tag, _attr(item), source)
        elif tag in ("vMerge", "hMerge"):
            put(tag, _attr(item, default="continue"), source)
        elif tag == "shd":
            put("shading", _attr(item, "fill"), source)
        elif tag in ("tblBorders", "tcBorders"):
            for side in item:
                vals = [_attr(side)]
                size = _attr(side, "sz")
                if size and size.isdigit():
                    vals.append(f"{int(size) / 8:g}pt")
                vals.append(_attr(side, "color"))
                put(tag + "." + side.tag.removeprefix(W), " ".join(filter(None, vals)), source)


def table_context(tbl, tr, tc, styles, table_index):
    """Return structural information and pPr/rPr layers for the nearest table."""
    style_id = _attr(tbl.find(W + "tblPr/" + W + "tblStyle"))
    chain = styles.chain("table", style_id)
    grid = tbl.findall(W + "tblGrid/" + W + "gridCol")
    rows = list(_members(tbl, "tr"))
    cells = list(_members(tr, "tc")) if tr is not None else []
    row = rows.index(tr) + 1 if tr in rows else None
    cell = cells.index(tc) + 1 if tc in cells else None
    if (tr is not None and row is None) or (tc is not None and cell is None):
        styles.warn(f"Table {table_index}: cannot locate row or cell in its parent")

    def span(c):
        return _count(c, "tcPr/" + W + "gridSpan", 1, styles)

    def skipped(r, side):
        return _count(r, "trPr/" + W + "grid" + side, 0, styles)

    col = end = None
    if cell is not None:
        col = 1 + skipped(tr, "Before") + sum(span(c) for c in cells[:cell - 1])
        end = col + span(tc) - 1
    ncols = len(grid) or max((skipped(r, "Before") + skipped(r, "After")
                              + sum(span(c) for c in _members(r, "tc")) for r in rows), default=0)
    conditions = _conditions(tbl, chain, row, len(rows), col, end, ncols, styles)
    layers = list(chain)
    for condition in conditions:
        for source, style in chain:
            for part in style.findall(W + "tblStylePr"):
                if _attr(part, "type") == condition:
                    layers.append((f"{source}/{condition}", part))

    props = {}

    def put(key, value, source):
        if value is not None:
            assign(props, key, value, source)

    if row is not None:
        put("cantSplit", "false", DEFAULT)
        put("rowHeight", "auto", DEFAULT)
    if col is not None:
        put("gridSpan", "1", DEFAULT)
        if grid and end > len(grid):
            styles.warn(f"Table {table_index} row {row}: cell {cell} extends beyond tblGrid")
        elif grid:
            tracks = grid[col - 1:end]
            put("gridCol", " + ".join(_width(t) or "?" for t in tracks), "tblGrid")
            widths = [_attr(t, "w", "") for t in tracks]
            if all(w.isdigit() for w in widths):
                put("gridWidth", f"{sum(map(int, widths)) / 20:g}pt", "tblGrid")
    for source, layer in layers:
        for key in ("tblPr", "trPr", "tcPr"):
            if (key == "trPr" and row is None) or (key == "tcPr" and cell is None):
                continue
            _properties(layer.find(W + key), source + "/" + key, put)
    for node, key in ((tbl, "tblPr"), (tr, "tblPrEx"), (tr, "trPr"), (tc, "tcPr")):
        if node is not None:
            _properties(node.find(W + key), "direct " + key, put)
    info = {"index": table_index, "row": row, "cell": cell, "column": col,
            "style_chain": [source for source, _ in chain], "conditions": conditions,
            "properties": props}
    return info, layers
