"""Optional Word PDF evidence. Compare only unambiguous normalized text spans."""
from collections import Counter
from itertools import groupby
import re
from statistics import mean, median
from unicodedata import normalize


def _text(s):
    return "".join(normalize("NFKC", s).split()).replace("\u00ad", "")


def _glyphs(pdf):
    # Keep the PDF's text order. A glyph may expand to multiple letters (ligatures).
    for page in pdf.pages:
        for c in page.chars:
            name = re.sub(r"^[A-Z]{6}\+", "", c.get("fontname") or "")
            m = c.get("matrix")
            y = m[5] if m and not (m[1] or m[2]) and m[0] > 0 and m[3] > 0 else None
            margin = None
            if y is not None and min(y, page.height - y) < page.height * .08:
                margin = "top" if y > page.height / 2 else "bottom"
            for ch in _text(c["text"]):
                yield ch, page.page_number, name, y, c.get("size", 0), margin


def _steps(glyphs):
    steps = []
    for _, group in groupby(glyphs, key=lambda g: g[1]):
        page = list(group)
        if any(g[3] is None for g in page):
            return [], "旋转文字或缺少基线坐标"
        # Superscripts and subscripts share the dominant baseline of their line.
        tolerance = max(1, median(g[4] for g in page) * .55)
        lines = []
        for g in page:
            if not lines or abs(lines[-1][0] - g[3]) > tolerance:
                lines.append([])
            lines[-1].append(g[3])
        baselines = list(map(median, lines))
        for a, b in zip(baselines, baselines[1:]):
            if a - b <= tolerance:
                return [], "基线顺序不明确"
            steps.append(round(a - b, 2))
    return steps, None if steps else "同页内不足两行"


# Limit fallback claims to recognized family pairs. A localized name or a
# PostScript face suffix alone is not evidence of a substituted font.
_ALIASES = {
    "宋体": "simsun", "黑体": "simhei", "楷体": "kaiti", "仿宋": "fangsong",
    "微软雅黑": "microsoftyahei", "微軟正黑體": "microsoftjhenghei",
    "苹方简": "pingfangsc", "苹方简体": "pingfangsc", "宋体简": "songtisc",
    "楷体简": "kaitisc", "华文仿宋": "stfangsong",
}
_KNOWN = set(_ALIASES.values()) | {
    "arial", "timesnewroman", "calibri", "cambria", "aptos", "helvetica",
    "couriernew", "libertinusserif", "notoserifsc", "notosanssc", "dengxian",
}


def _family(name):
    key = re.sub(r"[^\w]", "", name.casefold())
    key = re.sub(r"(?:ps|regular|bold|italic|medium|mt)+$", "", key)
    return _ALIASES.get(key, key)


def _suspects(runs, glyphs):
    chars = [(ch, r.get("properties", {})) for r in runs for ch in _text(r["text"])]
    if "".join(c for c, _ in chars) != "".join(g[0] for g in glyphs):
        return []
    counts = Counter()
    for (ch, props), (_, _, face, *_) in zip(chars, glyphs):
        if not ch.isalpha():
            continue
        if ch.isascii():
            slot = "ascii"
        elif "\u3400" <= ch <= "\u9fff" or "\u3040" <= ch <= "\u30ff" or "\uac00" <= ch <= "\ud7af":
            slot = "eastAsia"
        else:
            continue
        prop = props.get("font." + slot) or props.get("font", {}).get(slot) or {}
        expected = prop.get("value")
        if not isinstance(expected, str):
            continue
        a, b = _family(expected), _family(face)
        if a in _KNOWN and b in _KNOWN and a != b:
            counts[expected, face] += 1
    return [{"expected": a, "actual": b, "characters": n}
            for (a, b), n in counts.items() if n >= 3]


def attach_rendered(paragraphs, pdf_path, warn):
    """Attach measurements without altering resolved DOCX properties."""
    try:
        import pdfplumber
        with pdfplumber.open(str(pdf_path)) as pdf:
            glyphs = list(_glyphs(pdf))
    except Exception as exc:
        reason = f"无法读取 Word PDF（需 pdfplumber） · {exc}"
        warn(reason)
        for p in paragraphs:
            p["rendered"] = {"status": "unavailable", "reason": reason}
        return

    streams = [("".join(g[0] for g in glyphs), glyphs)]
    # Word sometimes emits a page number before the paragraph continuation.
    # Only ignore a number alone in the margin, never digits embedded in text.
    body = []
    for margin, group in groupby(glyphs, key=lambda g: (g[1], g[5])):
        line = list(group)
        if not (margin[1] is not None and len(line) <= 4 and all(g[0].isdecimal() for g in line)):
            body.extend(line)
    if len(body) != len(glyphs):
        streams.append(("".join(g[0] for g in body), body))
    texts = [_text(p["text"]) for p in paragraphs]
    counts = Counter(texts)
    for p, text in zip(paragraphs, texts):
        if not text:
            p["rendered"] = {"status": "unmatched", "reason": "空段落"}
            continue
        for stream, index in streams:
            start = stream.find(text)
            if start == -1:
                continue
            if counts[text] != 1 or stream.find(text, start + 1) != -1:
                p["rendered"] = {"status": "ambiguous", "reason": "段落文本重复"}
                break
            span = index[start:start + len(text)]
            steps, reason = _steps(span)
            p["rendered"] = {
                "status": "matched",
                "pages": sorted({g[1] for g in span}),
                "fonts": sorted({g[2] for g in span if g[2]}),
                "baseline_steps_pt": steps,
                "mean_baseline_pt": round(mean(steps), 2) if steps else None,
                "suspected_fallbacks": _suspects(p.get("runs", []), span),
            }
            if reason:
                p["rendered"]["reason"] = reason
            break
        else:
            p["rendered"] = {"status": "unmatched", "reason": "未找到完整段落"}


def format_rendered(rendered):
    if rendered["status"] != "matched":
        return "PDF · " + rendered["reason"]
    pages = ",".join(map(str, rendered["pages"]))
    fonts = ", ".join(rendered["fonts"]) or "未知"
    steps = rendered["baseline_steps_pt"]
    spacing = f"{rendered['mean_baseline_pt']:g} pt（平均，{len(steps)} 处）" if steps else rendered["reason"]
    result = f"PDF 页 {pages} · 字体 {fonts} · 行基线间距 {spacing}"
    for f in rendered["suspected_fallbacks"]:
        result += f" · 疑似字体替换 {f['expected']} → {f['actual']}（{f['characters']} 字符）"
    return result
