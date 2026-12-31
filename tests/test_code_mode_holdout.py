import importlib.util
import json
from pathlib import Path
import sys
import unittest

SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
sys.path.insert(0, str(SCRIPTS))
spec = importlib.util.spec_from_file_location("code_mode_study", SCRIPTS / "code-mode-turns.py")
study = importlib.util.module_from_spec(spec)
spec.loader.exec_module(study)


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


if __name__ == "__main__":
    unittest.main()
