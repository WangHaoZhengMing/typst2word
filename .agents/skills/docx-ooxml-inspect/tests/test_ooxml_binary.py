"""Exercise binary selection without invoking Cargo or an installed converter."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import ooxml_binary as binary


class BinaryTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.skill = self.root / ".agents/skills/docx-ooxml-inspect"
        self.crate = self.root / "crates" / binary.NAME
        self.file(self.root / "Cargo.toml")
        self.file(self.crate / "Cargo.toml")
        self.file(self.crate / "src/sub/mod.rs")
        self.cargo = "/fake/cargo"
        self.installed = None
        self.addCleanup(binary.resolve_binary.cache_clear)
        binary.resolve_binary.cache_clear()
        self.start(patch.dict(os.environ, {"OOXML_TYPST_BIN": "", "CARGO_TARGET_DIR": ""}))
        self.start(patch.object(binary, "SKILL_DIR", self.skill))
        self.start(patch.object(binary.shutil, "which",
                                side_effect=lambda name: self.cargo if name == "cargo" else self.installed))
        self.run_cmd = self.start(patch.object(binary.subprocess, "run"))
        self.run_cmd.return_value = subprocess.CompletedProcess([], 0, "", "")

    def start(self, patcher):
        self.addCleanup(patcher.stop)
        return patcher.start()

    def file(self, path, stamp=10):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.touch()
        os.utime(path, (stamp, stamp))
        return path

    def test_override_takes_precedence_and_fails_loudly(self):
        override = self.file(self.root / "my binary")
        os.environ["OOXML_TYPST_BIN"] = str(override)
        self.assertEqual(binary.resolve_binary(), override)
        self.run_cmd.side_effect = PermissionError("denied")
        with self.assertRaisesRegex(RuntimeError, "OOXML_TYPST_BIN.*denied"):
            binary.resolve_binary(effective=True)
        self.assertEqual(self.run_cmd.call_count, 2)

    def test_newest_usable_target_and_cache(self):
        os.environ["CARGO_TARGET_DIR"] = "build"
        with patch.object(binary, "EXE", "ooxml-typst.exe"):
            release = self.file(self.root / "build/release" / binary.EXE, 20)
            debug = self.file(self.root / "build/debug" / binary.EXE, 30)
            self.run_cmd.side_effect = [OSError("wrong architecture"), self.run_cmd.return_value]
            self.assertEqual(binary.resolve_binary(), release)
            self.assertEqual(binary.resolve_binary(), release)
            self.assertEqual([call.args[0][0] for call in self.run_cmd.call_args_list],
                             [str(debug), str(release)])

    def test_stale_source_build_and_custom_artifact(self):
        self.file(self.root / "target/debug" / binary.EXE, 15)
        self.file(self.crate / "src/sub/mod.rs", 20)
        output = self.file(self.root / "other target/debug" / binary.EXE)
        stdout = "\n".join(json.dumps({"reason": "compiler-artifact", "target": {"name": name},
                                      "executable": path})
                           for name, path in [("unrelated", "ignore"), (binary.NAME, str(output))])
        self.run_cmd.return_value = subprocess.CompletedProcess([], 0, stdout, "")
        self.assertEqual(binary.resolve_binary(effective=True), output)
        build, probe = self.run_cmd.call_args_list
        self.assertEqual(build.kwargs["cwd"], self.root)
        self.assertEqual(build.args[0][:7], [self.cargo, "build", "--locked", "-p", binary.NAME,
                                             "--bin", binary.NAME])
        self.assertEqual(probe.args[0], [str(output), "effective", "--help"])

    def test_missing_target_build_failure_is_preserved(self):
        self.file(self.skill / "bin" / binary.EXE)
        self.run_cmd.return_value = subprocess.CompletedProcess([], 101, "", "lockfile outdated")
        with self.assertRaisesRegex(RuntimeError, "lockfile outdated"):
            binary.resolve_binary()
        self.run_cmd.assert_called_once()

    def test_cargo_without_executable(self):
        self.run_cmd.return_value = subprocess.CompletedProcess([], 0, 'log\n{"reason":"build-finished"}', "")
        with self.assertRaisesRegex(RuntimeError, "did not report an executable"):
            binary.resolve_binary()

    def test_standalone_skill_ignores_workspace(self):
        self.installed = str(self.file(self.root / "installed" / binary.EXE))
        with patch.object(binary, "SKILL_DIR", self.root / "other/skills/docx-ooxml-inspect"):
            self.assertEqual(binary.resolve_binary(), Path(self.installed))
        self.assertEqual(self.run_cmd.call_args.args[0], [self.installed, "xml2dsl", "--help"])
        self.run_cmd.assert_called_once()

    def test_no_cargo_old_bundled_converter(self):
        self.cargo = None
        legacy = self.file(self.skill / "bin" / binary.EXE)
        self.assertEqual(binary.resolve_binary(), legacy)
        self.run_cmd.return_value = subprocess.CompletedProcess([], 2, "", "unknown command")
        with self.assertRaisesRegex(RuntimeError, "effective"):
            binary.resolve_binary(effective=True)
        self.assertEqual(self.run_cmd.call_args.args[0], [str(legacy), "effective", "--help"])

    def test_no_cargo_no_binary(self):
        self.cargo = None
        with self.assertRaisesRegex(RuntimeError, "OOXML_TYPST_BIN"):
            binary.resolve_binary()
        self.run_cmd.assert_not_called()


if __name__ == "__main__":
    unittest.main()
