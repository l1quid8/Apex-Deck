import { useCallback, useEffect, useRef, useState } from "react";
import type { Backend, ProviderLogin, ProviderLoginProgress } from "./backend";

export const LOGINS_CAPABILITY = "provider_logins_v1";

/** Whether tools on this machine can be signed in from here. */
export const signsIn = (backend: Backend) =>
  typeof backend.providerLoginList === "function" && (!backend.supports || backend.supports(LOGINS_CAPABILITY));

export type LoginTool = ProviderLogin["tool"];

export const LOGIN_NAMES: Record<LoginTool, string> = { claude_code: "Claude Code", codex: "Codex", gemini: "Antigravity", grok: "Grok", muse: "Muse Code" };

/** One tool as a row shows it: signed in only when every login its agents use is. */
export function loginSummary(list: readonly ProviderLogin[], tool: LoginTool): { state: ProviderLogin["state"]; missing: ProviderLogin["store"][]; stores: ProviderLogin["store"][] } | null {
  const own = list.filter((item) => item.tool === tool);
  if (own.length === 0) return null;
  const missing = own.filter((item) => item.state === "signed_out").map((item) => item.store);
  return { state: missing.length ? "signed_out" : own.some((item) => item.state === "unknown") ? "unknown" : "signed_in", missing, stores: own.map((item) => item.store) };
}

/** Which logins the machine has, read again when one changes. */
export function useProviderLogins(backend: Backend, wanted = true) {
  const supported = signsIn(backend);
  const [state, setState] = useState<{ backend: Backend; list: ProviderLogin[] } | null>(null);
  const [round, setRound] = useState(0);
  useEffect(() => {
    if (!supported || !wanted) return;
    let live = true;
    let asked = 0;
    const load = () => {
      const mine = ++asked;
      // Without an answer the rows just show no sign-in.
      backend.providerLoginList!().then((list) => { if (live && mine === asked) setState({ backend, list }); }, () => {});
    };
    load();
    const stop = backend.onProvidersChanged?.(load).catch(() => undefined);
    return () => { live = false; void stop?.then((off) => off?.()); };
  }, [backend, supported, wanted, round]);
  const reload = useCallback(() => setRound((n) => n + 1), []);
  return { supported, list: state?.backend === backend ? state.list : [], reload };
}

const EVERY_MS = 1500;
const over = (step: ProviderLoginProgress | null) => step?.stage === "done" || step?.stage === "failed";

/** Runs one sign-in: starts it, follows it until it ends, and stops it when the screen goes away. */
export function useSignIn(backend: Backend, tool: LoginTool, store: ProviderLogin["store"]) {
  const [step, setStep] = useState<ProviderLoginProgress | null>(null);
  const [problem, setProblem] = useState("");
  const [round, setRound] = useState(0);
  const current = useRef("");
  current.current = step?.id ?? "";
  useEffect(() => {
    let live = true;
    let id = "";
    let timer: ReturnType<typeof setTimeout> | undefined;
    setStep(null); setProblem("");
    const words = (error: unknown) => (error instanceof Error ? error.message : String(error));
    const follow = async () => {
      if (!live) return;
      try {
        const next = await backend.providerLoginStatus!(id);
        if (!live) return;
        setStep(next); setProblem("");
        if (over(next)) return;
      } catch (error) {
        if (!live) return;
        // Someone else began the same sign-in, or the machine restarted: this one won't come back.
        if (/sign-in is over/.test(words(error))) return setStep((now) => now && { ...now, stage: "failed", url: null, code: null, problem: words(error) });
        setProblem(words(error));
      }
      timer = setTimeout(() => void follow(), EVERY_MS);
    };
    backend.providerLoginStart!(tool, store).then((first) => {
      id = first.id;
      // Closed before the page came: nobody is left to finish it.
      if (!live) return void backend.providerLoginCancel!(id).catch(() => {});
      setStep(first);
      if (!over(first)) timer = setTimeout(() => void follow(), EVERY_MS);
    }, (error) => { if (live) setProblem(words(error)); });
    return () => { live = false; clearTimeout(timer); if (id) void backend.providerLoginCancel!(id).catch(() => {}); };
  }, [backend, tool, store, round]);
  const submit = async (code: string) => {
    if (!step) return;
    const { id } = step;
    setProblem("");
    try {
      const next = await backend.providerLoginSubmit!(id, code);
      // A late answer never replaces a newer sign-in's.
      setStep((now) => (now?.id === id ? next : now));
    } catch (error) { if (current.current === id) setProblem(error instanceof Error ? error.message : String(error)); }
  };
  return { step, problem: step?.stage === "failed" ? step.problem || "The sign-in failed." : problem, submit, again: () => setRound((n) => n + 1) };
}
