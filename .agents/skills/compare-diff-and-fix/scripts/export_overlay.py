#!/usr/bin/env python3
"""Export a registered Typst (black) and Word (red) comparison PDF on macOS."""
from __future__ import annotations

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from visual_compare import export_docx_to_pdf_via_word, find_repo_root


def choose(prompt: str) -> Path:
    # Pass the label as data. File names never become AppleScript source.
    script = """
    on run argv
        try
            return POSIX path of (choose file with prompt (item 1 of argv))
        on error number -128
            return ""
        end try
    end run
    """
    result = subprocess.check_output(["osascript", "-e", script, prompt], text=True).rstrip("\n")
    if not result:
        raise SystemExit(0)
    return Path(result)


def resolve_inputs(first: Path | None, second: Path | None) -> tuple[Path, Path | None]:
    if first is None:
        first = choose("选择 Typst 源文件（.typ）或 Typst 导出的 PDF")
        if first.suffix.lower() == ".pdf":
            second = choose("选择 Word 导出的 PDF 或 Word 文档（.docx）")
    if first.suffix.lower() not in (".typ", ".pdf"):
        raise ValueError("第一个文件应为 Typst 源文件或 Typst 导出的 PDF。")
    if first.suffix.lower() == ".pdf" and second is None:
        raise ValueError("请在 Typst PDF 后提供 Word 导出的 PDF 或 DOCX 文件。")
    if second and second.suffix.lower() not in (".docx", ".pdf"):
        raise ValueError("第二个文件应为 Word 导出的 PDF 或 DOCX 文件。")
    for path in [first, second]:
        if path is not None and not path.is_file():
            raise ValueError(f"找不到文件 {path}")
    return first.absolute(), second.absolute() if second else None


def convert(source: Path, target: Path) -> None:
    root = find_repo_root()
    if (root / "Cargo.toml").is_file() and shutil.which("cargo"):
        command = ["cargo", "run", "--locked", "-j", "2", "-p", "typst2word", "--"]
    elif installed := shutil.which("typst2word"):
        command = [installed]
    elif (root / "target/release/typst2word").is_file():
        command = [str(root / "target/release/typst2word")]
    else:
        raise ValueError("自动生成 Word 需要 Cargo 或已安装的 typst2word。也可以直接选择两份 PDF。")
    subprocess.run([*command, source, target], cwd=root, check=True,
                   env=dict(os.environ, RAYON_NUM_THREADS="2"))


def publish(result: Path, source: Path, output: Path | None) -> Path:
    # Never replace a manual edit or a previous comparison, even in concurrent exports.
    base = source.stem + "-红黑对比"
    number = 1
    while True:
        suffix = "" if number == 1 else f" ({number})"
        dst = output or source.with_name(base + suffix + ".pdf")
        try:
            file = dst.open("xb")
        except FileExistsError:
            if output:
                raise ValueError(f"输出文件已存在，请选择新文件名。\n{output}") from None
            number += 1
            continue
        try:
            with file, result.open("rb") as src:
                shutil.copyfileobj(src, file)
        except BaseException:
            dst.unlink(missing_ok=True)
            raise
        return dst


def export(first: Path, second: Path | None, output: Path | None) -> Path:
    if output:
        if output.suffix.lower() != ".pdf" or os.path.lexists(output):
            raise ValueError(f"请指定一个尚不存在的 .pdf 文件。\n{output}")
        output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="typst2word-overlay-") as folder:
        work = Path(folder)
        typst_pdf = first
        if first.suffix.lower() == ".typ":
            print("正在编译 Typst 原稿…", flush=True)
            typst_pdf = work / "typst.pdf"
            subprocess.run(["typst", "compile", "--jobs", "2", first, typst_pdf], check=True)
        if second is None:
            print("正在生成 Word 文档…", flush=True)
            second = work / "converted.docx"
            convert(first, second)
        word_pdf = second
        if second.suffix.lower() == ".docx":
            print("正在使用 Microsoft Word 导出 PDF…", flush=True)
            word_pdf = work / "word.pdf"
            export_docx_to_pdf_via_word(second, word_pdf)
        print("正在逐页叠印…", flush=True)
        result = work / "overlay.pdf"
        script = Path(__file__).resolve().with_name("pdf_overlay.swift")
        subprocess.run(["swift", "-O", script, typst_pdf, word_pdf, result], check=True)
        return publish(result, first, output)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("typst", type=Path, nargs="?", help="Typst source or PDF (no arguments opens the picker)")
    parser.add_argument("word", type=Path, nargs="?", help="Word PDF or DOCX (auto-generated for .typ)")
    parser.add_argument("-o", "--output", type=Path, help="New comparison PDF, defaults to the Typst file's directory")
    parser.add_argument("--open", action="store_true", help="Open the finished comparison")
    args = parser.parse_args()
    try:
        first, second = resolve_inputs(args.typst, args.word)
        output = export(first, second, args.output.absolute() if args.output else None)
        print(f"已导出 {output}", flush=True)
        if args.open or args.typst is None:
            subprocess.run(["open", output], check=True)
        return 0
    except (ValueError, OSError, RuntimeError, subprocess.SubprocessError) as exc:
        print(f"导出失败。{exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
