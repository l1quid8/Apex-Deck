"""Read-only first-party subscription checks for the Code Mode holdout.

Return no account details to the study log. No command here starts inference,
consumes a reset grant, or changes billing preferences.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from threading import Timer
import urllib.request


MODELS = {
    "codex": ("gpt-6.2-sol", "gpt-6.2-astra"),
    "claude_code": ("claude-opus-5-5",),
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


def claude_check(env):
    login = json.loads(metadata(["claude", "auth", "status", "--json"], env))
    require(login.get("authMethod") == "claude.ai" and login.get("loggedIn") is True
            and login.get("apiProvider") == "firstParty" and login.get("subscriptionType"),
            "Claude is not using a first-party subscription")
    config = Path(env.get("CLAUDE_CONFIG_DIR", Path.home() / ".claude"))
    if sys.platform == "darwin" and "CLAUDE_CONFIG_DIR" not in env:
        saved = metadata(["security", "find-generic-password", "-s", "Claude Code-credentials", "-w"], env)
    else:
        saved = (config / ".credentials.json").read_bytes()
    token = json.loads(saved)["claudeAiOauth"]["accessToken"]
    version = metadata(["claude", "--version"], env).decode().split()[0]
    request = urllib.request.Request("https://api.anthropic.com/api/oauth/usage", headers={
        "Authorization": "Bearer " + token, "anthropic-beta": "oauth-2025-04-20",
        "User-Agent": f"claude-cli/{version} (external, cli)"})
    class FixedOrigin(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, req, fp, code, msg, headers, newurl):
            raise EnrollmentError("Claude usage endpoint redirected")

    with urllib.request.build_opener(FixedOrigin).open(request, timeout=15) as reply:
        usage = json.load(reply)
    require((usage.get("extra_usage") or {}).get("is_enabled") is False
            and (usage.get("spend") or {}).get("enabled") is False,
            "Claude pay-as-you-go usage is enabled or unknown")
    windows = [usage[k] for k in ("five_hour", "seven_day", "seven_day_opus") if usage.get(k)]
    require(windows and all(0 <= w["utilization"] < 100 for w in windows),
            "Claude included quota unavailable")


def _check(family, model, env):
    require(model in MODELS.get(family, ()), "Model outside this subscription study")
    if family == "codex":
        codex_check(model, env)
    elif family == "claude_code":
        claude_check(env)
    else:
        # The study's provider meter also turns off AI credit overages in the
        # launch's --settings, preserving Deck's read-only permission rules.
        models = metadata(["agy", "models"], env).decode().splitlines()
        require(any(line.split("\t")[0] == model for line in models), "Model absent from agy catalog")
        usage = json.loads(metadata(["agy", "usage", "--json"], env))
        groups = usage["command"]["data"]["groups"]
        group = next((g for g in groups if g.get("name") == "Gemini Models"), {})
        require(group.get("buckets") and all(b["remaining_fraction"] > 0 for b in group["buckets"]),
                "Gemini included quota unavailable")

def check(family, model, env):
    try:
        _check(family, model, env)
    except EnrollmentError:
        raise
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError, AttributeError) as error:
        # Provider output and exception strings can include account data.
        raise EnrollmentError(f"Subscription preflight unavailable ({type(error).__name__})") from None
