import importlib.util
from contextlib import redirect_stderr
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import textwrap
from types import SimpleNamespace
import unittest
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
sys.path.insert(0, str(SCRIPTS))
spec = importlib.util.spec_from_file_location("code_mode_study", SCRIPTS / "code-mode-turns.py")
study = importlib.util.module_from_spec(spec)
spec.loader.exec_module(study)
DEBUG = Path(os.environ.get("CARGO_TARGET_DIR", SCRIPTS.parent / "target")).resolve() / "debug"


class HoldoutScoring(unittest.TestCase):
    model = "gemini-4-neon-high"
    truth = {"count": 1, "total": -4}

    def turn(self):
        key = "cli-batch-1"
        return {
            "result": {"answer": json.dumps(self.truth)},
            "steps": [
                {"key": key, "label": "Run Code Mode batch", "status": "done", "native_status": None},
                {"key": key + ":batch:0", "label": "Read log", "status": "done"},
            ],
            "observed_models": [self.model],
            "provider_launches": [{"observed": [self.model]}, {"observed": [self.model]}],
        }

    def test_forced_arm_requires_executed_child_even_with_right_answer(self):
        row = self.turn()
        study.score(row, self.truth, "forced", self.model)
        self.assertTrue(row["valid_correct"])
        self.assertEqual(row["native_unreported_status"], 1)
        row["steps"].pop()
        study.score(row, self.truth, "forced", self.model)
        self.assertTrue(row["correct"])
        self.assertFalse(row["valid_correct"])
        study.score(row, self.truth, "off", self.model)
        self.assertFalse(row["arm_compliant"])

    def test_denials_and_unverified_followup_rounds_disqualify_exact_answers(self):
        for change in [
            {"denied_actions": ["write"]}, {"agy_denied_actions": 1},
            {"provider_launches": [{"observed": [self.model]}, {"observed": []}]},
            {"observed_models": [self.model, "different-model"]},
        ]:
            with self.subTest(change=change):
                row = {**self.turn(), **change}
                study.score(row, self.truth, "selective", self.model)
                self.assertTrue(row["correct"])
                self.assertFalse(row["valid_correct"])

    def test_duplicate_fields_do_not_score_as_exact(self):
        row = self.turn()
        row["result"]["answer"] = '{"count":42,"count":1,"total":-4}'
        study.score(row, self.truth, "selective", self.model)
        self.assertFalse(row["correct"])

    def test_partial_round_counters_stay_unknown_without_losing_denials(self):
        events = [
            {"launch": 1, "provider_launch": True}, {"launch": 2, "provider_launch": True},
            {"launch": 1, "agy_cli_turns": 1, "agy_model_responses": 1, "agy_denied_actions": 1},
            {"launch": 1, "agy_model_responses": 1},
            {"launch": 2, "agy_model_responses": 1},
        ]
        counters = study.turn_counters(events)
        self.assertIsNone(counters["agy_cli_turns"])
        self.assertEqual(counters["agy_model_responses"], 3)
        row = {**self.turn(), **counters}
        study.score(row, self.truth, "selective", self.model)
        self.assertFalse(row["valid_correct"])
        events.append({"launch": 2, "agy_cli_turns": 0})
        self.assertEqual(study.turn_counters(events)["agy_cli_turns"], 1)

    @unittest.skipUnless(sys.platform == "darwin" and (DEBUG / "examples/code_mode_turn").is_file()
                         and (DEBUG / "apex-deck-codex-hook").is_file(),
                         "requires the macOS example driver and MCP relay binaries")
    def test_forced_arm_through_claude_mcp_relay(self):
        with tempfile.TemporaryDirectory() as home:
            # Script only the provider's stdio protocol. Deck runs the real
            # relay, dispatches the read and produces all the scored steps.
            provider = Path(home) / "claude"
            provider.write_text(textwrap.dedent("""\
                #!/usr/bin/env python3
                import json, subprocess, sys
                json.loads(sys.stdin.readline())
                config = json.loads(sys.argv[sys.argv.index("--mcp-config") + 1])
                server = config["mcpServers"]["apex-code-mode"]
                plan = {"stages": [[{"id": "r", "tool": "read_file", "args": {"path": "input.txt"}}]],
                        "output": {"$ref": "r"}}
                request = {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                           "params": {"name": "deck_code_mode", "arguments": plan}}
                with subprocess.Popen([server["command"], *server["args"]], stdin=subprocess.PIPE,
                                      stdout=subprocess.PIPE, text=True) as relay:
                    print(json.dumps(request), file=relay.stdin, flush=True)
                    reply = json.loads(relay.stdout.readline())
                    assert "fixture-marker" in reply["result"]["content"][0]["text"]
                    relay.stdin.close()
                answer = '{"count":1,"total":-4}'
                model = sys.argv[sys.argv.index("--model") + 1]
                print(json.dumps({"type": "assistant", "message": {"model": model,
                                  "content": [{"type": "text", "text": answer}]}}))
                print(json.dumps({"type": "result", "subtype": "success", "result": answer}))
                """))
            provider.chmod(0o755)
            args = SimpleNamespace(driver=DEBUG / "examples/code_mode_turn", family="claude_code",
                                   model="fixture-model", suite="classic")
            env = {"HOME": home, "PATH": os.pathsep.join((home, str(Path(sys.executable).parent), "/usr/bin", "/bin")),
                   "APEX_DECK_BIN": str(DEBUG / "apex-deck-codex-hook")}
            with patch.dict(os.environ, env, clear=True), patch.object(study, "DRIVER_TIMEOUT", 12):
                row = study.run(args, {"input.txt": "fixture-marker\n"}, "Read input.txt.", "forced")
            study.score(row, self.truth, "forced", args.model)
            self.assertTrue(row["valid_correct"], row["result"])
            self.assertEqual(row["executed_batches"], 1)
            self.assertEqual(row["completed_native_children"], 1)
            self.assertTrue(row["batch_traces"])


@unittest.skipUnless(os.name == "posix", "requires POSIX process groups")
class DriverCleanup(unittest.TestCase):
    def test_unverified_cleanup_records_row_and_stops_study(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "codex").symlink_to(sys.executable)
            out = root / "results.jsonl"
            args = ["runner", "--family", "codex", "--model", "fixture", "--driver", "/usr/bin/true",
                    "--tasks", "lookup", "--repeats", "1", "--out", str(out)]
            env = {"PATH": temp, "APEX_DECK_BIN": sys.executable}
            with (patch.object(sys, "argv", args), patch.dict(os.environ, env),
                  patch.object(study, "stop_driver_session", side_effect=OSError("injected check failure")),
                  redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as stop):
                study.main()
            self.assertEqual(stop.exception.code, 74)
            [row] = [json.loads(line) for line in out.read_text().splitlines()]
            self.assertTrue(row["cleanup_error"])
            self.assertTrue(row["setup_error"])
            self.assertFalse(row["valid_correct"])

    def test_timeout_and_success_leave_no_provider_before_next_turn(self):
        for wait in (True, False):
            with self.subTest(timeout=wait), tempfile.TemporaryDirectory() as temp:
                pids = Path(temp) / "pids"
                # The Rust adapter starts its worker in a separate process
                # group. Model the worker, the metered provider and inherited
                # stdout, including a child already orphaned on normal exit.
                worker = ("import os, subprocess, sys, time\n"
                          "child = subprocess.Popen(['/bin/sleep', '30'])\n"
                          "with open(sys.argv[1] + '.tmp', 'w') as f:\n"
                          "    print(os.getpid(), child.pid, file=f)\n"
                          "os.replace(sys.argv[1] + '.tmp', sys.argv[1])\n"
                          "time.sleep(30)\n")
                driver = textwrap.dedent("""
                    import pathlib, subprocess, sys, time
                    subprocess.Popen([sys.executable, '-c', sys.argv[1], sys.argv[2]], process_group=0)
                    while not pathlib.Path(sys.argv[2]).exists():
                        time.sleep(0.01)
                    if sys.argv[3] == 'wait':
                        time.sleep(30)
                    print('done')
                    """)
                cmd = [sys.executable, "-c", driver, worker, pids, "wait" if wait else "exit"]
                # Allow both Python interpreters to start on busy runners.
                # The worker and its child would otherwise outlive this by 25s.
                with patch.object(study, "DRIVER_TIMEOUT", 5):
                    if wait:
                        with self.assertRaises(subprocess.TimeoutExpired):
                            study.driver_output(cmd, os.environ)
                    else:
                        self.assertEqual(study.driver_output(cmd, os.environ), b"done\n")
                recorded = pids.read_text().split()
                self.assertEqual(len(recorded), 2)
                for pid in recorded:
                    state = subprocess.run(["/bin/ps", "-p", pid, "-o", "stat="],
                                           capture_output=True).stdout.strip()
                    self.assertTrue(not state or state.startswith(b"Z"), f"provider pid {pid} still running")


if __name__ == "__main__":
    unittest.main()
