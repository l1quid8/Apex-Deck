#!/usr/bin/env python3
"""Transparent benchmark-only CLI relay. Persist model identity and counters, never frames."""
import json
import os
from pathlib import Path
import subprocess
import sys

provider = os.environ["STUDY_PROVIDER"]
args = sys.argv[1:]
if "app-server" not in args and "--output-format" not in args:
    os.execv(provider, [provider, *args])

family = os.environ.get("STUDY_FAMILY")
if family == "gemini" and os.environ.get("STUDY_HOLDOUT") == "1":
    # Both flags apply only to this process. Keep Deck's file permissions and
    # disable Google One credit fallback even when the desktop app enables it.
    args = args.copy()
    if "--settings" in args:
        idx = args.index("--settings") + 1
        settings = json.loads(args[idx])
        settings["useG1Credits"] = False
        args[idx] = json.dumps(settings)
    else:
        args += ["--settings", '{"useG1Credits":false}']
    if "--no-server" not in args:
        args.append("--no-server")

with Path(os.environ["STUDY_COUNTERS"]).open("a", buffering=1) as counters:
    launch = os.getpid()

    def record(**values):
        print(json.dumps({"launch": launch, **values}), file=counters)

    model_arg = args[args.index("--model") + 1] if "--model" in args else None
    record(provider_launch=True, model_arg=model_arg)
    with subprocess.Popen([provider, *args], stdout=subprocess.PIPE) as child:
        previous_total = None
        agy_steps = set()
        for line in child.stdout:
            try:
                event = json.loads(line)
            except (UnicodeDecodeError, ValueError):
                event = None
            if isinstance(event, dict):
                if event.get("type") == "assistant":
                    model = (event.get("message") or {}).get("model")
                    if model and not model.startswith("<"):
                        record(observed_model=model)
                if event.get("type") == "result":
                    if type(event.get("num_turns")) is int:
                        record(claude_model_turns=event["num_turns"])
                    # Summaries can include auxiliary models. Preserve those as
                    # a separate counter, and verify the model on assistant frames.
                    record(billed_models=list(event.get("modelUsage") or {}))
                if event.get("event") == "init":
                    model = (event.get("init") or {}).get("model")
                    if model:
                        record(observed_model=model)
                if event.get("event") == "step_update":
                    step = event.get("step_update") or {}
                    index = step.get("step_index")
                    if (step.get("state") == "DONE" and step.get("step_type") == "agent_response"
                            and type(index) is int and index not in agy_steps):
                        agy_steps.add(index)
                        record(agy_model_responses=1)
                if event.get("event") == "result" and isinstance(event.get("result"), dict):
                    denied = event["result"].get("denied_actions")
                    record(agy_results=1, agy_cli_turns=event["result"].get("num_turns"),
                           agy_denied_actions=len(denied) if isinstance(denied, list) else int(bool(denied)))
                result = event.get("result")
                if isinstance(result, dict) and "thread" in result and result.get("model"):
                    record(observed_model=result["model"])
                if event.get("method") == "thread/started":
                    model = event.get("params", {}).get("thread", {}).get("model")
                    if model:
                        record(observed_model=model)
                if event.get("method") == "model/rerouted":
                    model = event.get("params", {}).get("toModel")
                    if model:
                        record(observed_model=model)
                if event.get("method") == "thread/tokenUsage/updated":
                    total = event.get("params", {}).get("tokenUsage", {}).get("total", {})
                    if total and total != previous_total:
                        record(codex_usage_updates=1)
                        previous_total = total
            sys.stdout.buffer.write(line)
            sys.stdout.buffer.flush()
        sys.exit(child.wait())
