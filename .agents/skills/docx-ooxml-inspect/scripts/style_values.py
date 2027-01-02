"""Resolve WordprocessingML property sources without loading a rendering engine."""
from __future__ import annotations

import posixpath
import xml.etree.ElementTree as ET

W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
A = "{http://schemas.openxmlformats.org/drawingml/2006/main}"
DEFAULT = "implicit"
DIRECT = "direct pPr"


def value(el, key="val", default=None):
    return el.get(W + key, default) if el is not None else default


def on(raw):
    return raw.lower() not in ("0", "false", "off", "no")


def units(raw, divisor=20, suffix="pt"):
    try:
        return f"{int(raw) / divisor:.6g}{suffix}"
    except ValueError:
        return raw  # Already qualified length, e.g. '12pt'.


def prop(val, source, **details):
    return {"value": val, "source": source, **details}


def assign(out, name, val, source, **details):
    """Keep override evidence, including explicit false overriding an inherited true."""
    previous = out.get(name)
    if previous and previous["source"] != DEFAULT:
        details["overrides"] = [*previous.get("overrides", []),
                                {k: v for k, v in previous.items() if k != "overrides"}]
    out[name] = prop(val, source, **details)


class Styles:
    def __init__(self, package):
        self.warnings = []
        rels = "word/_rels/document.xml.rels"
        paths = {}
        if rels in package.namelist():
            for rel in ET.fromstring(package.read(rels)):
                if rel.get("TargetMode") == "External":
                    continue
                target = posixpath.join("word", rel.get("Target", ""))
                paths[rel.get("Type", "").split("/")[-1]] = posixpath.normpath(target).lstrip("/")

        def part(name, default=None):
            path = paths.get(name, "word/" + (default or name) + ".xml")
            if path in package.namelist():
                return ET.fromstring(package.read(path))
            if name in paths:
                self.warn(f"Missing {name} part {path}")
            return ET.Element("missing")

        styles = part("styles")
        self.defaults = {}
        self.nodes = {}
        for node in styles.findall(W + "style"):
            kind, sid = value(node, "type", "paragraph"), value(node, "styleId")
            self.nodes[kind, sid] = node
            if on(value(node, "default", "0")):
                self.defaults[kind] = sid
        self.doc_defaults = {
            tag: styles.find(f"{W}docDefaults/{W}{tag}Default/{W}{tag}")
            for tag in ("pPr", "rPr")
        }
        numbering = part("numbering")
        self.nums = {value(n, "numId"): n for n in numbering.findall(W + "num")}
        self.abstract = {value(n, "abstractNumId"): n for n in numbering.findall(W + "abstractNum")}
        self.fonts = {}
        for font in part("fontTable").findall(W + "font"):
            alt = value(font.find(W + "altName"))
            embedded = [tag for tag in ("Regular", "Bold", "Italic", "BoldItalic")
                        if font.find(W + "embed" + tag) is not None]
            meta = {}
            if alt:
                meta["alternate"] = alt
            if embedded:
                meta["embedded"] = embedded
            if meta:
                meta["metadata_source"] = "fontTable.xml"
                self.fonts[value(font, "name", "").casefold()] = meta
        self.theme = part("theme", "theme/theme1").find(f".//{A}fontScheme")
        self.theme_lang = part("settings").find(W + "themeFontLang")

    def warn(self, message):
        if message not in self.warnings:
            self.warnings.append(message)

    def chain(self, kind, sid):
        """Resolve only basedOn, never next (following paragraph) or link (paired style)."""
        if sid and (kind, sid) not in self.nodes:
            self.warn(f"Missing {kind} style {sid}, using document default if available")
            sid = None
        sid = sid or self.defaults.get(kind)
        path = []
        while sid:
            if sid in path:
                self.warn(f"Cyclic {kind} basedOn chain {' -> '.join(path + [sid])}")
                break
            node = self.nodes.get((kind, sid))
            if node is None:
                self.warn(f"Missing base {kind} style {sid} for {path[-1]}")
                break
            path.append(sid)
            sid = value(node.find(W + "basedOn"))
        return [(f"{kind} style {name}", self.nodes[kind, name]) for name in reversed(path)]

    def number_layers(self, p_layers, style_id):
        """List level paragraph properties precede paragraph styles. Its rPr is label-only."""
        num_id = level = None
        for _, pr in p_layers:
            num = pr.find(W + "numPr")
            if num is not None:
                num_id = value(num.find(W + "numId"), default=num_id)
                level = value(num.find(W + "ilvl"), default=level)
        if not num_id or num_id == "0":
            return []
        num = self.nums.get(num_id)
        abstract = self.abstract.get(value(num.find(W + "abstractNumId"))) if num is not None else None
        if abstract is None:
            self.warn(f"Missing numbering definition for numId {num_id}")
            return []
        candidates = abstract.findall(W + "lvl")
        if level is None and style_id:
            level = next((value(n, "ilvl") for n in candidates
                          if value(n.find(W + "pStyle")) == style_id), None)
        level = level or "0"
        name = f"numbering {num_id} level {level}"
        result = [(name, n) for n in candidates if value(n, "ilvl") == level]
        for override in num.findall(W + "lvlOverride"):
            lvl = override.find(W + "lvl")
            if value(override, "ilvl") == level and lvl is not None:
                result.append((name + " override", lvl))
        return result

    def theme_font(self, token, language):
        group = "major" if token.startswith("major") else "minor"
        scheme = self.theme.find(A + group + "Font") if self.theme is not None else None
        slot = "ea" if token.endswith("EastAsia") else "cs" if token.endswith("Bidi") else "latin"
        if scheme is not None:
            base = scheme.find(A + slot)
            if base is not None and base.get("typeface"):
                return base.get("typeface")
            # Empty <ea/> and <cs/> select a script-specific font from the theme.
            lang = (language or "").lower()
            script = {"ja": "Jpan", "ko": "Hang", "ar": "Arab", "fa": "Arab",
                      "he": "Hebr", "th": "Thai", "hi": "Deva"}.get(lang.split("-")[0])
            if lang.startswith("zh"):
                script = "Hant" if any(x in lang for x in ("hant", "-hk", "-tw", "-mo")) else "Hans"
            for font in scheme.findall(A + "font"):
                if script and font.get("script") == script and font.get("typeface"):
                    return font.get("typeface")
        self.warn(f"Unresolved theme font {token} ({language or 'unknown language'})")
        return f"[{token}]"


def properties(layers, tag):
    return [(name, node) for name, base in layers if (node := base.find(W + tag)) is not None]


def paragraph_values(layers):
    out = {name: prop("false", DEFAULT) for name in ("keepNext", "keepLines", "pageBreakBefore")}
    spacing = {}
    for src, pr in layers:
        for name in ("keepNext", "keepLines", "pageBreakBefore", "widowControl", "contextualSpacing",
                     "snapToGrid", "autoSpaceDE", "autoSpaceDN"):
            flag = pr.find(W + name)
            if flag is not None:
                assign(out, name, str(on(value(flag, default="1"))).lower(), src)
        sp = pr.find(W + "spacing")
        if sp is not None:
            for key, raw in sp.attrib.items():
                if key.startswith(W):
                    assign(spacing, key[len(W):], raw, src)

    for side in ("before", "after"):
        auto = spacing.get(side + "Autospacing")
        lines = spacing.get(side + "Lines")
        if auto and on(auto["value"]):
            out[side] = {**auto, "value": "auto", "attribute": side + "Autospacing"}
        elif lines:
            out[side] = {**lines, "value": units(lines["value"], 100, " lines"), "attribute": side + "Lines"}
        else:
            item = spacing.get(side, prop("0", DEFAULT))
            out[side] = {**item, "value": units(item["value"])}

    rule = spacing.get("lineRule", prop("auto", DEFAULT))
    out["lineRule"] = rule
    item = spacing.get("line")
    if item is None and rule["value"] != "auto":
        out["line"] = prop("unspecified", DEFAULT)
    else:
        item = item or prop("240", DEFAULT)
        raw = item["value"]
        height = units(raw, 240, "x") if rule["value"] == "auto" else units(raw)
        out["line"] = {**item, "value": height, "raw": raw}
    return out


def run_values(styles, layers):
    out = {"spacing": prop("0pt", DEFAULT)}
    languages = {key: value(styles.theme_lang, key) for key in ("eastAsia", "bidi", "val")}
    for _, pr in layers:
        lang = pr.find(W + "lang")
        for key in languages:
            languages[key] = value(styles.theme_lang, key) or value(lang, key) or languages[key]
    for src, pr in layers:
        for tag, scale in (("spacing", 20), ("sz", 2), ("szCs", 2), ("kern", 2)):
            raw = value(pr.find(W + tag))
            if raw is not None:
                assign(out, tag, units(raw, scale), src, raw=raw)
        fonts = pr.find(W + "rFonts")
        if fonts is None:
            continue
        for slot in ("ascii", "hAnsi", "eastAsia", "cs"):
            # A theme reference wins within one layer. A more local explicit
            # face replaces an inherited theme reference for that script only.
            theme = value(fonts, slot + "Theme") or (value(fonts, "cstheme") if slot == "cs" else None)
            face = value(fonts, slot)
            if theme:
                key = {"eastAsia": "eastAsia", "cs": "bidi"}.get(slot, "val")
                face = styles.theme_font(theme, languages[key])
            if face:
                meta = dict(styles.fonts.get(face.casefold(), {}))
                if theme:
                    meta["theme"] = theme
                assign(out, "font." + slot, face, src, **meta)
    return out
