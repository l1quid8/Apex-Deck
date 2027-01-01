import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))
import code_mode_subscription as subscription

spec = importlib.util.spec_from_file_location("study_turns", SCRIPTS / "code-mode-turns.py")
study = importlib.util.module_from_spec(spec)
spec.loader.exec_module(study)
METER = SCRIPTS / "code-mode-provider-meter.py"
DRIVER = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve() / "debug" / "examples" / "code_mode_turn"
MODEL = "gemini-4-neon-high"

FAKE_AGY = '''#!/usr/bin/env python3
import json
import os
import re
import sys

args = sys.argv[1:]
with open(os.environ["FIXTURE_CALLS"], "a") as stream:
    print(json.dumps(args), file=stream)
if args == ["models"]:
    print("gemini-4-neon-high")
elif args == ["usage", "--json"]:
    print(json.dumps({"command": {"data": {"groups": [
        {"name": "Gemini Models", "buckets": [{"remaining_fraction": 1}]}]}}}))
else:
    print(json.dumps({"event": "init", "init": {"model": "gemini-4-neon-high"}}))
    prompt = json.loads(sys.stdin.read())["message"]["content"]
    if "Deck provides Apex Code Mode" in prompt and "These tool calls already ran." not in prompt:
        marker = re.search(r"DECK_UCU_[0-9a-f]+", prompt).group()
        example, _ = json.JSONDecoder().raw_decode(prompt[prompt.index('{"aggregate":'):])
        answer = marker + " " + json.dumps({"tool": "deck_code_mode", "arguments": example})
    elif "These tool calls already ran." in prompt:
        record = json.loads(prompt.strip().splitlines()[-1])
        answer = json.dumps(json.loads(record["result"])["output"])
    else:
        answer = json.dumps({"count":1,"total":-4})
    print(json.dumps({"event": "result", "result": {"status": "SUCCESS", "response": answer}}))
'''


@unittest.skipUnless(os.name == "posix", "The provider meter uses a shebang")
class MeterTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        # The test PATH contains no live provider, login helper, or relay.
        (self.bin / "python3").symlink_to(sys.executable)
        self.provider = self.bin / "agy"
        self.provider.write_text(FAKE_AGY)
        self.provider.chmod(0o755)
        self.calls = self.root / "calls"
        self.counters = self.root / "counters"
        self.env = {"PATH": str(self.bin), "STUDY_PROVIDER": str(self.provider),
                    "STUDY_FAMILY": "gemini", "STUDY_HOLDOUT": "1",
                    "STUDY_COUNTERS": str(self.counters), "FIXTURE_CALLS": str(self.calls)}
        self.flags = ["--model", MODEL, "--input-format", "stream-json", "--output-format", "stream-json"]

    def meter(self, args):
        message = json.dumps({"event": "user", "message": {"role": "user", "content": "Meter check"}})
        return subprocess.run([METER, *args], env=self.env, cwd=self.root, input=message, text=True,
                              capture_output=True, timeout=5)

    def recorded_calls(self):
        return [json.loads(line) for line in self.calls.read_text().splitlines()]

    def test_inline_and_file_settings_preserve_permissions_and_disable_credits(self):
        permissions = {"deny": ["command(*)"]}
        original = {"useG1Credits": True, "permissions": permissions, "useg1credits": True}
        path = self.root / "session settings.json"
        path.write_text(json.dumps(original))
        for opts in [["--settings", json.dumps(original)], ["--settings=" + path.name, "--no-server"]]:
            with self.subTest(opts=opts):
                proc = self.meter(self.flags + opts)
                self.assertEqual(proc.returncode, 0, proc.stderr)
                args = self.recorded_calls()[-1]
                self.assertEqual(args.count("--no-server"), 1)
                self.assertEqual(json.loads(args[args.index("--settings") + 1]),
                                 {"permissions": permissions, "useG1Credits": False})
        self.assertEqual(json.loads(path.read_text()), original)
        counters = [json.loads(line) for line in self.counters.read_text().splitlines()]
        self.assertEqual(sum(e.get("observed_model") == MODEL for e in counters), 2)

    def test_unsupported_launches_never_reach_provider(self):
        for args in [[], ["-p", "prompt"], ["--output-format", "text"], ["app-server"],
                     self.flags + ["--server"], self.flags + ["--no-server=false"],
                     self.flags + ["--settings", "missing"], self.flags + ["--settings", "{broken"],
                     self.flags + ["--settings", "{}", "--settings={}"]]:
            with self.subTest(args=args):
                self.assertNotEqual(self.meter(args).returncode, 0)
                self.assertFalse(self.calls.exists())

    def test_lookup_refuses_shadowing_and_unexecutable_wrapper_before_driver(self):
        wrappers = self.root / "wrappers"
        wrappers.mkdir()
        wrapper = wrappers / "agy"
        env = {"PATH": os.pathsep.join(map(str, [wrappers, self.bin]))}
        wrapper.symlink_to(METER)
        subscription.require_meter("gemini", wrappers, env)
        with self.assertRaises(subscription.EnrollmentError):
            subscription.require_meter("gemini", wrappers, {"PATH": str(self.bin) + os.pathsep + env["PATH"]})
        wrapper.unlink()
        wrapper.touch(mode=0o644)
        with self.assertRaises(subscription.EnrollmentError):
            subscription.require_meter("gemini", wrappers, env)
        self.assertFalse(self.calls.exists())

    @unittest.skipUnless(DRIVER.is_file(), "Build the code_mode_turn example for transport coverage")
    def test_every_driver_round_uses_the_meter(self):
        options = SimpleNamespace(family="gemini", model=MODEL, suite="holdout", driver=DRIVER)
        for arm, rounds in [("off", 1), ("forced", 2)]:
            with self.subTest(arm=arm), patch.dict(os.environ, {
                    "PATH": os.path.relpath(self.bin), "FIXTURE_CALLS": str(self.calls),
                    "APEX_DECK_BIN": sys.executable}):
                row = study.run(options, {"meters/a.log": 'USE {"day":true,"watts":-4}'}, "Read meters.", arm)
                study.score(row, {"count": 1, "total": -4}, arm, MODEL)
                self.assertTrue(row["valid_correct"], row["result"])
                self.assertEqual(row["executed_batches"], rounds - 1)
                self.assertEqual(row["completed_native_children"], 2 * (rounds - 1))
                self.assertEqual(row["native_partial_replies"], 0)
                self.assertEqual([launch["observed"] for launch in row["provider_launches"]], [[MODEL]] * rounds)
                metadata, usage, *inference = self.recorded_calls()
                self.assertEqual([metadata, usage], [["models"], ["usage", "--json"]])
                self.assertEqual(len(inference), rounds)
                for args in inference:
                    self.assertIn("--no-server", args)
                    settings = json.loads(args[args.index("--settings") + 1])
                    self.assertIs(settings["useG1Credits"], False)
                    self.assertIn("write_file(*)", settings["permissions"]["deny"])
                self.calls.unlink()


if __name__ == "__main__":
    unittest.main()
