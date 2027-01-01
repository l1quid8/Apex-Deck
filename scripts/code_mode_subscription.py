"""Read-only first-party subscription checks for the Code Mode holdout.

Return no account details to the study log. No command here starts inference,
consumes a reset grant, or changes billing preferences.
"""
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import sys
from threading import Timer
import time
import urllib.error
import urllib.request


SHARED_CLAUDE_MODELS = ("claude-fable-5-2", "claude-mythos-5-2")
MODELS = {
    "codex": ("gpt-6.2-sol", "gpt-6.2-astra"),
    "claude_code": ("claude-opus-5-5", *SHARED_CLAUDE_MODELS),
    "gemini": ("gemini-4-neon-low", "gemini-4-neon-medium", "gemini-4-neon-high",
               "gemini-4-neon-xhigh"),
}
PROGRAMS = {"codex": "codex", "claude_code": "claude", "gemini": "agy"}


def subscription_env():
    blocked = ("ANTHROPIC_", "CLAUDE_CODE_USE_", "OPENAI_", "AZURE_OPENAI_",
               "GOOGLE_", "GEMINI_", "AGY_", "VERTEX_", "APEX_GATEWAY_", "CODEX_API_")
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(blocked) and k != "CLAUDE_CODE_OAUTH_TOKEN"}
    # The preflight and driver change working directories. Resolve relative
    # entries now so both use the same installed provider and interpreter.
    env["PATH"] = os.pathsep.join(os.path.abspath(entry) for entry in os.get_exec_path(env))
    return env


class EnrollmentError(ValueError):
    """A public, account-independent reason the study could not enroll a turn."""


def require(condition, reason):
    if not condition:
        raise EnrollmentError(reason)


def require_meter(family, meter_dir, env):
    # The example driver inherits this PATH. On Unix Deck searches each
    # directory for agy, gemini, then antigravity, and starts the chosen name.
    # Windows resolves .exe/.cmd launchers instead of the study's shebang.
    name = PROGRAMS[family]
    wrapper = meter_dir / name
    require(os.name == "posix" and env["PATH"].split(os.pathsep, 1)[0] == str(meter_dir)
            and shutil.which(name, path=env["PATH"]) == str(wrapper)
            and wrapper.resolve() == Path(__file__).with_name("code-mode-provider-meter.py").resolve(),
            "The provider meter could not be selected before launch")


def metadata(args, env):
    return subprocess.check_output(args, env=env, timeout=20, stderr=subprocess.DEVNULL)


def codex_check(model, env):
    calls = [
        {"id": 1, "method": "initialize", "params": {"clientInfo": {"name": "apex_deck", "version": "1"},
                                                    "capabilities": {"experimentalApi": True}}},
        {"method": "initialized", "params": {}},
        {"id": 2, "method": "account/read", "params": {"refreshToken": False}},
        {"id": 3, "method": "account/rateLimits/read"},
        {"id": 4, "method": "config/read", "params": {}},
        {"id": 5, "method": "model/list", "params": {"limit": 100, "includeHidden": True}},
    ]
    # Freeze the working directory as the same isolated fixture used for the turn.
    # Read a response before closing stdin; the server may discard piped requests on EOF.
    with subprocess.Popen(["codex", "app-server", "--stdio"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, env=env) as proc:
        timer = Timer(25, proc.kill)
        timer.start()
        try:
            replies = {}
            for call in calls:
                print(json.dumps(call), file=proc.stdin, flush=True)
                if "id" in call:
                    for line in proc.stdout:
                        frame = json.loads(line)
                        if frame.get("id") == call["id"]:
                            replies[call["id"]] = frame.get("result") or {}
                            break
        finally:
            timer.cancel()
            proc.kill()
    require(replies.get(2, {}).get("account", {}).get("type") == "chatgpt",
            "Codex is not using ChatGPT subscription auth")
    config = replies.get(4, {}).get("config", {})
    require(config.get("model_provider") == "openai" and not config.get("openai_base_url")
            and "openai" not in (config.get("model_providers") or {}),
            "Codex is not using the built-in OpenAI provider")
    models = replies.get(5, {}).get("data", [])
    require(any(m.get("model") == model for m in models), "Model absent from Codex catalog")
    limits = replies.get(3, {}).get("rateLimits") or {}
    credits = limits.get("credits") or {}
    require(credits.get("hasCredits") is False and credits.get("unlimited") is False
            and str(credits.get("balance")) in ("0", "0.0", "0.00"),
            "Codex purchase-credit fallback cannot be excluded")
    windows = [limits[k] for k in ("primary", "secondary") if limits.get(k)]
    require(windows and not limits.get("rateLimitReachedType")
            and all(0 <= w["usedPercent"] < 100 for w in windows),
            "Codex included quota unavailable")


def claude_metadata(env, version, path):
    require(path in ("/api/oauth/usage", "/v1/models?limit=1000"), "Unknown Claude metadata request")
    config = Path(env.get("CLAUDE_CONFIG_DIR", Path.home() / ".claude"))
    if sys.platform == "darwin" and "CLAUDE_CONFIG_DIR" not in env:
        saved = metadata(["security", "find-generic-password", "-s", "Claude Code-credentials", "-w"], env)
    else:
        saved = (config / ".credentials.json").read_bytes()
    token = json.loads(saved)["claudeAiOauth"]["accessToken"]
    request = urllib.request.Request("https://api.anthropic.com" + path, headers={
        "Authorization": "Bearer " + token, "anthropic-beta": "oauth-2025-04-20",
        "anthropic-version": "2023-06-01", "User-Agent": f"claude-cli/{version} (external, cli)"})
    class FixedOrigin(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, req, fp, code, msg, headers, newurl):
            raise EnrollmentError("Claude usage endpoint redirected")

    with urllib.request.build_opener(FixedOrigin).open(request, timeout=15) as reply:
        return json.load(reply)


def claude_read(env, version, path):
    # Only retry transient metadata reads. Never replay an inference or use
    # stale eligibility. A longer server delay stops this stream for review.
    for backoff in (5, 15, None):
        try:
            return claude_metadata(env, version, path)
        except urllib.error.HTTPError as error:
            code = error.code
            delay = (error.headers or {}).get("Retry-After", "0")
            error.close()
            if (code not in (429, 502, 503, 504) or backoff is None
                    or not re.fullmatch(r"[0-9]{1,2}", delay) or int(delay) > 30):
                raise EnrollmentError(f"Claude subscription preflight unavailable (HTTP {code})") from None
            time.sleep(max(backoff, int(delay)))


def claude_check(env, model):
    login = json.loads(metadata(["claude", "auth", "status", "--json"], env))
    tier = login.get("subscriptionType")
    require(login.get("authMethod") == "claude.ai" and login.get("loggedIn") is True
            and login.get("apiProvider") == "firstParty" and tier,
            "Claude is not using a first-party subscription")
    version = metadata(["claude", "--version"], env).decode().split()[0]
    shared = model in SHARED_CLAUDE_MODELS
    if shared:
        require(tier in ("max", "ultra"), "Claude tier does not confirm included model usage")
        require(re.fullmatch(r"[0-9]+[.][0-9]+[.][0-9]+", version)
                and tuple(map(int, version.split("."))) >= (2, 1, 321),
                "Claude CLI cannot confirm support for this study model")
        catalog = claude_read(env, version, "/v1/models?limit=1000")
        require(any(entry.get("id") == model for entry in catalog["data"]),
                "Requested model absent from the Claude account catalog")

    # Check immediately before inference. Never enable overage or redeem a reset.
    usage = claude_read(env, version, "/api/oauth/usage")
    require((usage.get("extra_usage") or {}).get("is_enabled") is False
            and (usage.get("spend") or {}).get("enabled") is False,
            "Claude pay-as-you-go usage is enabled or unknown")

    def available(key, ceiling=100):
        data = usage.get(key)
        used = data.get("utilization") if isinstance(data, dict) else None
        return type(used) in (int, float) and 0 <= used < ceiling

    # On Max/Ultra, Fable and Mythos share at most half of the weekly
    # allowance. Even without separate model counters their combined use
    # cannot exceed overall use. Stop conservatively at half overall.
    # https://support.claude.com/en/articles/14604842-cyber-verification-program
    require(available("five_hour") and available("seven_day", 50 if shared else 100),
            "Claude included quota unavailable")
    if shared:
        for key in ("seven_day_fable", "seven_day_mythos", "seven_day_fable_mythos"):
            require(key not in usage or available(key), "Claude shared quota unavailable or unverified")
    elif usage.get("seven_day_opus") is not None:
        require(available("seven_day_opus"), "Claude Opus included quota unavailable")


def gemini_quota(groups, model):
    # As in gemini_usage.rs, a named model bucket takes precedence over
    # the family. Do not fall back if that bucket is empty or ambiguous.
    model_words = set(model.split("-"))
    matches = []
    for group in groups:
        words = set(re.findall(r"[a-z0-9]+", group["name"].lower()))
        wanted = words - {"gemini", "models"}
        if (wanted and wanted <= model_words) or words == {"gemini", "models"}:
            matches.append((len(wanted), group))
    best = max((score for score, _ in matches), default=-1)
    candidates = [group for score, group in matches if score == best]
    require(len(candidates) == 1, "Gemini quota group unavailable or ambiguous")
    buckets = candidates[0]["buckets"]
    require(isinstance(buckets, list) and buckets and all(
        type(b.get("remaining_fraction")) in (int, float) and 0 < b["remaining_fraction"] <= 1
        for b in buckets), "Gemini included quota unavailable")


def _check(family, model, env):
    require(model in MODELS.get(family, ()), "Model outside this subscription study")
    if family == "codex":
        codex_check(model, env)
    elif family == "claude_code":
        claude_check(env, model)
    else:
        # The study's provider meter also turns off AI credit overages in the
        # launch's --settings, preserving Deck's read-only permission rules.
        models = metadata(["agy", "models"], env).decode().splitlines()
        require(any(line.split("\t")[0] == model for line in models), "Model absent from agy catalog")
        usage = json.loads(metadata(["agy", "usage", "--json"], env))
        gemini_quota(usage["command"]["data"]["groups"], model)

def check(family, model, env):
    try:
        _check(family, model, env)
    except EnrollmentError:
        raise
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, IndexError, TypeError, AttributeError) as error:
        # Provider output and exception strings can include account data.
        raise EnrollmentError(f"Subscription preflight unavailable ({type(error).__name__})") from None
