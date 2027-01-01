import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
import urllib.error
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


class IncludedGeminiModels(unittest.TestCase):
    def check(self, *groups):
        usage = {"command": {"data": {"groups": [
            {"name": name, "buckets": [{"remaining_fraction": value} for value in fractions]}
            for name, fractions in groups
        ]}}}
        with patch.object(subscription, "metadata", side_effect=[MODEL.encode(), json.dumps(usage).encode()]):
            subscription.check("gemini", MODEL, {})

    def test_most_specific_quota_wins_and_exhaustion_blocks_launch(self):
        family = ("Gemini Models", [1])
        self.check(family, ("Gemini 4 Argon", [0]))
        self.check(("Gemini 4 Neon", [0]), ("Neon High", [0]), ("Gemini 4 Neon High", [0.3, 0.5]))
        for buckets in [[0], [0.2, 0], [], [True], [1.1], [float("nan")], [None]]:
            with self.subTest(buckets=buckets), self.assertRaises(subscription.EnrollmentError):
                self.check(family, ("Gemini 4 Neon", buckets))
        with self.assertRaises(subscription.EnrollmentError):
            self.check(family, ("Gemini 4 Neon", [1]), ("Neon High", [0]))
        with self.assertRaises(subscription.EnrollmentError):
            self.check(("Gemini 4 Argon", [1]))


class IncludedClaudeModels(unittest.TestCase):
    premium = ("claude-fable-5-2", "claude-mythos-5-2")

    def check(self, model, *, tier="max", version="2.1.353", listed=True, updates=None):
        login = dict(authMethod="claude.ai", loggedIn=True, apiProvider="firstParty", subscriptionType=tier)
        usage = dict(five_hour={"utilization": 10}, seven_day={"utilization": 20},
                     extra_usage={"is_enabled": False}, spend={"enabled": False})
        usage.update(updates or {})
        catalog = {"data": [{"id": model if listed else "claude-opus-5-5"}]}

        def metadata(args, env):
            if args[1] == "auth":
                return json.dumps(login).encode()
            if args[1] == "--version":
                return version.encode()
            raise AssertionError("Unexpected launch")

        with (patch.object(subscription, "metadata", side_effect=metadata),
              patch.object(subscription, "claude_metadata") as read):
            read.side_effect = lambda env, ver, path: catalog if path.startswith("/v1/models") else usage
            subscription.check("claude_code", model, {})
            paths = [call.args[2] for call in read.call_args_list]
            expected = ["/api/oauth/usage"]
            if model in self.premium:
                expected.insert(0, "/v1/models?limit=1000")
            self.assertEqual(paths, expected)

    def test_read_only_checks_retry_transient_responses_with_backoff(self):
        def response(code, delay):
            return urllib.error.HTTPError("", code, "", {"Retry-After": delay}, None)

        path = "/api/oauth/usage"
        with (patch.object(subscription, "claude_metadata", side_effect=[
            response(429, "0"), response(503, "16"), {"ok": True}]) as fetch,
              patch("time.sleep") as pause):
            self.assertEqual(subscription.claude_read({}, "2.1.353", path), {"ok": True})
            self.assertEqual(fetch.call_count, 3)
            self.assertEqual([c.args[0] for c in pause.call_args_list], [5, 16])

        for code, delay, attempts in [(401, "1", 1), (403, "1", 1), (429, "90", 1),
                                       (429, "bad", 1), (429, "0", 3)]:
            with (self.subTest(code=code, delay=delay),
                  patch.object(subscription, "claude_metadata", side_effect=response(code, delay)) as fetch,
                  patch("time.sleep") as pause):
                with self.assertRaises(subscription.EnrollmentError):
                    subscription.claude_read({}, "2.1.353", path)
                self.assertEqual(fetch.call_count, attempts)
                self.assertEqual(pause.call_count, attempts - 1)

    def test_opus_has_its_own_quota_and_no_shared_catalog_requirement(self):
        self.check("claude-opus-5-5", tier="pro", updates={"seven_day": {"utilization": 60}})
        with self.assertRaises(subscription.EnrollmentError):
            self.check("claude-opus-5-5", updates={"seven_day_opus": {"utilization": 100}})

    def test_included_tier_and_exact_catalog_entry_are_required(self):
        for model in self.premium:
            for tier in ("max", "ultra"):
                with self.subTest(model=model, tier=tier):
                    self.check(model, tier=tier)
            for options in [{"tier": "pro"}, {"tier": "team"}, {"listed": False},
                            {"version": "2.1.320"}, {"version": "unknown"}, {"version": ""}]:
                with self.subTest(model=model, options=options), self.assertRaises(subscription.EnrollmentError):
                    self.check(model, **options)
        with self.assertRaises(subscription.EnrollmentError):
            self.check("claude-mythos-5-2-other")

    def test_overage_and_unverified_shared_quota_block_the_turn(self):
        for model in self.premium:
            for updates in [
                {"spend": {"enabled": True}}, {"extra_usage": {"is_enabled": True}},
                {"spend": None}, {"extra_usage": {}}, {"five_hour": None}, {"seven_day": None},
                {"seven_day_fable": {"utilization": 100}}, {"seven_day_mythos": {"utilization": False}},
                {"seven_day_fable": {}}, {"seven_day_fable": None},
                {"seven_day_fable_mythos": {"utilization": 100}},
                *({"seven_day": {"utilization": n}} for n in (False, -1, "3", 50, 100, float("nan"), float("inf"))),
            ]:
                with self.subTest(model=model, updates=updates), self.assertRaises(subscription.EnrollmentError):
                    self.check(model, updates=updates)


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

    def test_agent_response_counter_deduplicates_within_each_conversation(self):
        self.provider.write_text("""#!/usr/bin/env python3
import json, sys
sys.stdin.read()
for conversation in ["a", "a", "b"]:
    print(json.dumps({"event": "step_update", "step_update": {
        "conversation_id": conversation, "step_index": 0, "state": "DONE", "step_type": "agent_response"
    }}))
""")
        proc = self.meter(self.flags)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        counters = [json.loads(line) for line in self.counters.read_text().splitlines()]
        self.assertEqual(study.turn_counters(counters)["agy_model_responses"], 2)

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
