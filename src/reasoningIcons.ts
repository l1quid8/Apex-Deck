export const REASONING_ICONS = [
  { id: "chess", label: "Chess", sample: "medium" },
  { id: "brain", label: "Brain", sample: "" },
  { id: "dot", label: "Dot", sample: "" },
  { id: "linked-dots", label: "Linked dots", sample: "xhigh" },
  { id: "branches", label: "Branches", sample: "max" },
  { id: "pulse", label: "Pulse", sample: "xhigh" },
] as const;

export type ReasoningIconStyle = typeof REASONING_ICONS[number]["id"];
export const DEFAULT_REASONING_ICON: ReasoningIconStyle = "chess";

export function readReasoningIcon(value: unknown, fallback: ReasoningIconStyle = DEFAULT_REASONING_ICON): ReasoningIconStyle {
  return REASONING_ICONS.find(icon => icon.id === value)?.id ?? fallback;
}

export function reasoningIconLabel(value: ReasoningIconStyle) {
  return REASONING_ICONS.find(icon => icon.id === value)!.label;
}
