/** Whether Deck automatically compacts context when any model hits its context limit mid-turn. Defaults to off. */
export function autoCompactEnabled(raw: unknown): boolean {
  return (raw as { autoCompact?: unknown } | null)?.autoCompact === true;
}
