import { useCallback, useRef, useState } from "react";

export function usePhoneSending(activeKey: string) {
  const [pending, setPending] = useState(() => new Set<string>());
  // Admit sends synchronously, even when React batches multiple updates.
  const current = useRef(pending);
  const isSending = useCallback((key: string) => current.current.has(key), []);

  const begin = useCallback((key: string) => {
    if (current.current.has(key)) return null;
    const publish = (next: Set<string>) => {
      current.current = next;
      setPending(next);
    };
    const owned = new Set([key]);
    publish(new Set(current.current).add(key));
    return {
      reserve(nextKey: string) {
        if (!owned.size) return false;
        if (owned.has(nextKey)) return true;
        if (current.current.has(nextKey)) return false;
        owned.add(nextKey);
        publish(new Set(current.current).add(nextKey));
        return true;
      },
      release() {
        if (!owned.size) return;
        const next = new Set(current.current);
        for (const reserved of owned) next.delete(reserved);
        owned.clear();
        publish(next);
      },
    };
  }, []);

  return { sending: pending.has(activeKey), begin, isSending };
}
