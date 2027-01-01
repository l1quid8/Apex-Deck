"""Run matched full turns with an authenticated local CLI and APEX_DECK_BIN relay.

Build with cargo build -p apex-adapters --example code_mode_turn, then provide the
example executable as --driver, --family codex, claude_code or gemini, --model and --out.
Use --suite holdout for the larger corpus. --tasks, --arms, --start-repeat
and --repeats select a deterministic subset. --check-subscription does not run a turn.
Each invocation creates an exclusive JSONL file. Six orders per task balance arm
position. fresh_input includes cache creation. The Claude counter is num_turns;
Codex exposes distinct cumulative usage updates, a proxy for model round trips.
"""
import argparse
from contextlib import chdir
import hashlib
import itertools
import json
import os
from pathlib import Path
import random
import re
import shutil
import signal
import subprocess
import tempfile
import time

import code_mode_holdout
import code_mode_subscription as subscription

ARMS = ("off", "forced", "selective")
TASKS = ("lookup", "conditional", "indexed")
DRIVER_TIMEOUT = 210
DRIVER_CLEANUP_EXIT = 74


class DriverCleanupError(RuntimeError):
    """The next turn must not start until this session's workers have stopped."""


def fixture(seed, task):
    rng = random.Random(seed)
    files = {}
    rows = []
    selected = sorted(rng.sample(range(32), 7))
    for i in range(32):
        name = f"station-{i:02}.log"
        data = [{"band": rng.choice(["amber", "blue", "green"]),
                 "delay": rng.randrange(200), "lot": rng.getrandbits(44)}
                for _ in range(32)]
        noise = [rng.randbytes(100).hex() for _ in data]
        files[name] = "".join(f"note {n}\nSCAN {json.dumps(row)}\n"
                              for n, row in zip(noise, data))
        include = {"lookup": i == 7, "indexed": i in selected, "conditional": True}[task]
        if include:
            rows.extend(row for row in data if task != "conditional" or row["band"] == "amber")
    files["dispatch.txt"] = "\n".join(f"station-{i:02}.log" for i in selected) + "\n"
    scope = {"lookup": "Select every SCAN in station-07.log only.",
             "conditional": "Use all 32 station logs, selecting only scans whose band equals amber.",
             "indexed": "Select every SCAN in the station logs named in dispatch.txt."}[task]
    prompt = (scope + " Each SCAN line contains a JSON object after the prefix. "
              "Return only a JSON object with integer count (selected scans) and total (sum of their delay).")
    return files, prompt, {"count": len(rows), "total": sum(r["delay"] for r in rows)}


def read_events(path, errors):
    records = []
    with path.open("rb") as stream:
        for number, line in enumerate(stream, 1):
            try:
                event = json.loads(line)
                if not isinstance(event, dict):
                    raise ValueError("expected an event object")
                records.append(event)
            except (UnicodeError, ValueError) as error:
                errors.append(f"{path.name} line {number}: {error}")
    return records


def stop_driver_session(driver):
    # The adapter puts the provider in a new process group within our private
    # session. Killing the driver's group alone leaves the meter and CLI alive.
    if driver.returncode is None:
        driver.kill()
    if os.name == "nt":
        # The adapter owns Windows workers through kill-on-close Job handles.
        return
    deadline = time.monotonic() + 5
    while True:
        driver.poll()
        listing = subprocess.check_output(
            ["/bin/ps", "-U", str(os.getuid()), "-o", "pid=,stat="], timeout=3)
        found = False
        signaled = set()
        for line in listing.splitlines():
            pid, state = line.split()
            pid = int(pid)
            if state.startswith(b"Z"):
                continue
            try:
                if os.getsid(pid) == driver.pid:
                    found = True
                    group = os.getpgid(pid)
                    if group not in signaled:
                        os.killpg(group, signal.SIGKILL)
                        signaled.add(group)
            except ProcessLookupError:
                pass
        if not found:
            return
        if time.monotonic() >= deadline:
            raise OSError("Live processes remain in the driver session")
        time.sleep(0.05)


def driver_output(command, env):
    # A descendant can inherit stdout. A file lets us enforce the timeout on
    # the driver itself, even if that descendant outlives a successful driver.
    with tempfile.TemporaryFile() as output:
        driver = subprocess.Popen(command, env=env, stdout=output, stderr=subprocess.DEVNULL,
                                  start_new_session=os.name == "posix")
        try:
            status = driver.wait(timeout=DRIVER_TIMEOUT)
        finally:
            try:
                stop_driver_session(driver)
                driver.wait(timeout=5)
            except (OSError, subprocess.SubprocessError, ValueError) as error:
                raise DriverCleanupError(
                    f"Could not verify cleanup of driver session {driver.pid}; stopping the study") from error
        if status:
            raise subprocess.CalledProcessError(status, command)
        output.seek(0)
        return output.read()


def turn_counters(events):
    """Round totals require a reading for every launch, including zero."""
    launches = {e["launch"] for e in events if e.get("provider_launch")}
    counters = {}
    for metric in ("claude_model_turns", "codex_usage_updates", "agy_model_responses", "agy_cli_turns"):
        readings = [(e["launch"], e[metric]) for e in events
                    if e.get("launch") in launches and type(e.get(metric)) is int and e[metric] >= 0]
        complete = launches and {launch for launch, _ in readings} == launches
        counters[metric] = sum(value for _, value in readings) if complete else None
    # These are observed events, not estimates of model work. In particular
    # a denial disqualifies the answer even if a later round lacks counters.
    for metric in ("agy_results", "agy_denied_actions"):
        values = [e[metric] for e in events if type(e.get(metric)) is int]
        counters[metric] = sum(values) if values else None
    return counters


def run(args, files, prompt, arm):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        workspace = root / "fixture"
        workspace.mkdir()
        for name, content in files.items():
            path = workspace / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding="utf-8")
        state = root / "state"
        state.mkdir()
        name = subscription.PROGRAMS[args.family]
        provider = shutil.which(name)
        if not provider:
            raise FileNotFoundError(name)
        provider = os.path.abspath(provider)
        meter = root / "bin"
        meter.mkdir()
        (meter / name).symlink_to(Path(__file__).resolve().with_name("code-mode-provider-meter.py"))
        (root / "installed-relay").symlink_to(Path(os.environ["APEX_DECK_BIN"]).resolve(strict=True))
        relay = root / "study-relay"
        shutil.copy2(Path(__file__).with_name("code-mode-study-relay.py"), relay)
        counters = root / "counters.jsonl"
        holdout = args.suite == "holdout"
        clean_env = subscription.subscription_env() if holdout else os.environ
        if holdout:
            with chdir(workspace):
                subscription.check(args.family, args.model, clean_env)
        env = {**clean_env, "STUDY_FAMILY": args.family, "STUDY_HOLDOUT": "1" if holdout else "0",
               "APEX_DECK_BIN": str(relay), "STUDY_PROMPT": prompt, "STUDY_PROVIDER": provider,
               "STUDY_COUNTERS": str(counters), "PATH": str(meter) + os.pathsep + clean_env["PATH"]}
        if holdout:
            subscription.require_meter(args.family, meter, env)
        started = time.monotonic()
        try:
            row = json.loads(driver_output([args.driver, args.family, args.model, arm, workspace, state], env))
        except DriverCleanupError as error:
            row = {"result": {"error": str(error)}, "steps": [], "seconds": time.monotonic() - started,
                   "setup_error": True, "cleanup_error": True}
        except subprocess.TimeoutExpired:
            row = {"result": {"error": "timeout"}, "steps": [], "seconds": time.monotonic() - started}
        except (OSError, subprocess.SubprocessError, ValueError) as error:
            # Keep partial relay evidence when the driver exits or times out.
            row = {"result": {"error": str(error)}, "steps": [], "seconds": time.monotonic() - started,
                   "setup_error": True}
        capture_errors = []
        row["batch_traces"] = {
            path.stem: read_events(path, capture_errors)
            for path in sorted(root.glob("batches-*.jsonl"))
        }
        events = read_events(counters, capture_errors) if counters.exists() else []
        if capture_errors:
            row["capture_errors"] = capture_errors
        launches = {e["launch"]: {"model_arg": e.get("model_arg"), "observed": [], "billed": []}
                    for e in events if e.get("provider_launch")}
        for event in events:
            launch = launches.get(event.get("launch"))
            if launch is None:
                continue
            model = event.get("observed_model")
            if model and model not in launch["observed"]:
                launch["observed"].append(model)
            if event.get("billed_models"):
                launch["billed"] = event["billed_models"]
        row["provider_launches"] = list(launches.values())
        row["observed_models"] = sorted({m for launch in launches.values() for m in launch["observed"]})
        row.update(turn_counters(events))
        return row


def score(row, truth, arm, model, *, classic=False):
    def distinct_keys(pairs):
        if len(dict(pairs)) != len(pairs):
            raise ValueError("duplicate key")
        return dict(pairs)

    def matches(answer):
        try:
            value = json.loads(answer, object_pairs_hook=distinct_keys)
        except (UnicodeError, ValueError):
            return False
        return value == truth and all(type(n) is int for n in value.values())

    answer = row["result"].get("answer", "").strip()
    strict = matches(answer)
    unfenced = re.fullmatch(r"`{3}(?:json)?\s*([^\x60]*)\s*`{3}", answer)
    children = {s["key"] for s in row["steps"] if ":batch:" in s["key"] and s["status"] == "done"}
    parents = {s["key"]: s for s in row["steps"]
               if s["label"] == "Run Code Mode batch" and s["key"].startswith("cli-batch-")}
    batches = {key: s for key, s in parents.items() if s["status"] in ("done", "failed")}
    # Distinct successful child completion establishes real execution even when
    # the output filter subsequently fails. Invalid plans produce no children.
    ran = {key for key in batches if any(c.startswith(key + ":batch:") for c in children)}
    attempted = sum("plan" in e for events in row.get("batch_traces", {}).values() for e in events)
    arm_ok = arm == "selective" or (arm == "forced" and bool(ran)) or (
        arm == "off" and not attempted and not parents and not children)
    observed = row.get("observed_models", [])
    launches = row.get("provider_launches", [])
    mixed = any(m.removesuffix("[1m]") != model for m in observed)
    all_observed = bool(launches) and all(l["observed"] for l in launches)
    identity = all_observed and not mixed
    formatted = strict or bool(unfenced and matches(unfenced[1]))
    row.update(correct=formatted if classic else strict, strict_json_correct=strict,
               formatted_answer_correct=formatted,
               model_verification="match" if identity else ("mismatch" if mixed else "unreported"),
               arm_compliant=arm_ok, observed_model_matches=identity, native_batches=len(batches),
               attempted_batches=max(len(parents), attempted), executed_batches=len(ran),
               native_unreported_status=sum(s.get("native_status") not in ("ok", "partial")
                                            for s in batches.values()),
               completed_native_children=len(children),
               native_partial_replies=sum(s["native_status"] == "partial" for s in batches.values()),
               valid_correct=strict and arm_ok and identity and not row.get("capture_errors")
               and "error" not in row["result"] and not row.get("denied_actions")
               and not row.get("agy_denied_actions"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--family", required=True, choices=subscription.PROGRAMS)
    parser.add_argument("--model", required=True)
    parser.add_argument("--driver", type=Path)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--check-subscription", action="store_true")
    parser.add_argument("--suite", choices=("classic", "holdout"), default="classic")
    parser.add_argument("--seed", type=int, default=130001)
    parser.add_argument("--tasks", nargs="+")
    parser.add_argument("--arms", nargs="+", choices=ARMS)
    parser.add_argument("--start-repeat", type=int, default=0)
    parser.add_argument("--repeats", type=int, default=6)
    args = parser.parse_args()
    if args.check_subscription:
        try:
            clean_env = subscription.subscription_env()
            with tempfile.TemporaryDirectory() as tmp, chdir(tmp):
                subscription.check(args.family, args.model, clean_env)
        except subscription.EnrollmentError as error:
            parser.exit(1, f"{error}\n")
        print("Subscription preflight passed")
        return
    if not args.driver or not args.out:
        parser.error("live runs require --driver and --out")
    if args.suite == "classic" and args.family == "gemini":
        parser.error("the classic release comparison supports codex and claude_code")
    args.driver = args.driver.resolve(strict=True)
    tasks = code_mode_holdout.TASKS if args.suite == "holdout" else TASKS
    generate = code_mode_holdout.fixture if args.suite == "holdout" else fixture
    if args.tasks and set(args.tasks) - set(tasks):
        parser.error(f"{args.suite} tasks: {', '.join(tasks)}")
    if args.repeats < 1 or args.start_repeat < 0:
        parser.error("--repeats must be positive and --start-repeat nonnegative")
    orders = list(itertools.permutations(ARMS))
    with args.out.open("x", buffering=1) as log:
        for repeat in range(args.start_repeat, args.start_repeat + args.repeats):
            for index, task in enumerate(tasks):
                if args.tasks and task not in args.tasks:
                    continue
                seed = args.seed + len(tasks) * repeat + index
                files, prompt, truth = generate(seed, task)
                digest = hashlib.sha256(json.dumps(files, sort_keys=True).encode()).hexdigest()
                scope = code_mode_holdout.scope_files(files, task) if args.suite == "holdout" else None
                for arm in orders[(repeat + index) % len(orders)]:
                    if args.arms and arm not in args.arms:
                        continue
                    try:
                        row = run(args, files, prompt, arm)
                    except (OSError, subprocess.SubprocessError, ValueError, KeyError) as error:
                        row = {"result": {"error": f"{type(error).__name__}: {error}"}, "steps": [],
                               "setup_error": True}
                    score(row, truth, arm, args.model, classic=args.suite == "classic")
                    row.update(model=args.model, family=args.family, repeat=repeat, task=task, seed=seed,
                               suite=args.suite, arm=arm, expected=truth, fixture_sha256=digest,
                               scope_files=len(scope) if scope is not None else None,
                               scope_bytes=sum(len(files[p].encode()) for p in scope) if scope is not None else None,
                               fixture_files=len(files), fixture_bytes=sum(len(s.encode()) for s in files.values()))
                    print(json.dumps(row), file=log)
                    if row.get("cleanup_error"):
                        parser.exit(DRIVER_CLEANUP_EXIT, row["result"]["error"] + "\n")
                    if (args.suite == "holdout" and "error" not in row["result"]
                            and not row["observed_model_matches"]):
                        raise SystemExit(f"Observed model identity {row['model_verification']}; stopping this stream")
                    if "error" in row["result"]:
                        # Holdout timeouts are observed outcomes. Quota, auth or
                        # setup failures stop the stream with the evidence kept.
                        error = row["result"]["error"]
                        provider_block = re.search(
                            r"quota|usage limit|rate[ _-]?limit|[0-9]+[ -]hour limit|weekly limit|"
                            r"credits?|billing|spend limit|unauthori[sz]ed|forbidden|"
                            r"not (?:signed|logged) in|authenticat|(?:HTTP|status) (?:401|402|403|429)",
                            error, re.IGNORECASE)
                        if args.suite == "classic" or row.get("setup_error") or provider_block:
                            raise SystemExit(error)


if __name__ == "__main__":
    main()
