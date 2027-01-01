import { useCallback, useEffect, useState } from "react";
import type { Backend, ProviderConnection } from "./backend";

export const PROVIDERS_CAPABILITY = "provider_connections_v1";

/** Whether this machine keeps API providers. Older ones only know keys by name. */
export const keepsProviders = (backend: Backend) =>
  typeof backend.providerList === "function" && (!backend.supports || backend.supports(PROVIDERS_CAPABILITY));

/** The API providers on one machine, kept current when another window or phone changes them. */
export function useProviders(backend: Backend, wanted = true) {
  const supported = keepsProviders(backend);
  const [state, setState] = useState<{ backend: Backend; list: ProviderConnection[] | null; error: string } | null>(null);
  const [round, setRound] = useState(0);
  useEffect(() => {
    if (!supported || !wanted) return;
    let live = true;
    let asked = 0;
    const load = () => {
      const mine = ++asked;
      backend.providerList!().then(
        (list) => { if (live && mine === asked) setState({ backend, list, error: "" }); },
        (error: unknown) => { if (live && mine === asked) setState((now) => ({ backend, list: now?.backend === backend ? now.list : null, error: error instanceof Error ? error.message : String(error) })); },
      );
    };
    load();
    // A saved agent can bring a provider with it, so a change to those counts too.
    const stops = [backend.onProvidersChanged?.(load), backend.onSessionChanged?.(load)].map((stop) => stop?.catch(() => undefined));
    return () => { live = false; for (const stop of stops) void stop?.then((off) => off?.()); };
  }, [backend, supported, wanted, round]);
  const now = state?.backend === backend ? state : null;
  const reload = useCallback(() => setRound((n) => n + 1), []);
  return { supported, list: now?.list ?? null, error: now?.error ?? "", reload };
}
