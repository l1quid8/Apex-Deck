import { DEFAULT_REASONING_ICON, readReasoningIcon, type ReasoningIconStyle } from '../reasoningIcons.ts';
import { applyAppearance, defaultAppearanceSettings, readAppearance, type AppearanceSettings, type AppearanceValues } from '../themes.ts';
import { isChipStyle, type ChipStyle } from '../botChip.ts';
import { DEFAULT_REPLY_NAMES, readReplyNames, type ReplyNames } from '../replyNames.ts';
import { DEFAULT_THINKING_INDICATOR, readThinkingIndicator, type ThinkingIndicator } from '../thinkingMotion.ts';

export const PHONE_REASONING_ICON_KEY = 'apex-deck.phone.reasoning-icon.v1';

export function loadPhoneReasoningIcon(storage: Pick<Storage, 'getItem'>): ReasoningIconStyle {
  try { return readReasoningIcon(storage.getItem(PHONE_REASONING_ICON_KEY)); }
  catch { return DEFAULT_REASONING_ICON; }
}

export function savePhoneReasoningIcon(storage: Pick<Storage, 'setItem'>, value: ReasoningIconStyle): boolean {
  try { storage.setItem(PHONE_REASONING_ICON_KEY, value); return true; }
  catch { return false; }
}

export const PHONE_CHIP_STYLE_KEY = 'apex-deck.phone.chip-style.v1';

export function loadPhoneChipStyle(storage: Pick<Storage, 'getItem'>): ChipStyle {
  try {
    const value = storage.getItem(PHONE_CHIP_STYLE_KEY);
    return isChipStyle(value) ? value : 'classic';
  } catch { return 'classic'; }
}

export function savePhoneChipStyle(storage: Pick<Storage, 'setItem'>, value: ChipStyle): boolean {
  try { storage.setItem(PHONE_CHIP_STYLE_KEY, value); return true; }
  catch { return false; }
}

export const PHONE_REPLY_NAMES_KEY = 'apex-deck.phone.reply-names.v1';

export function loadPhoneReplyNames(storage: Pick<Storage, 'getItem'>): ReplyNames {
  try { return readReplyNames(storage.getItem(PHONE_REPLY_NAMES_KEY)); }
  catch { return DEFAULT_REPLY_NAMES; }
}

export function savePhoneReplyNames(storage: Pick<Storage, 'setItem'>, value: ReplyNames): boolean {
  try { storage.setItem(PHONE_REPLY_NAMES_KEY, value); return true; }
  catch { return false; }
}

export const PHONE_THREAD_PULLS_KEY = 'apex-deck.phone.thread-pulls.v1';

/** Whether a thread's pull request shows under its title. On until turned off on this phone. */
export function loadPhoneThreadPulls(storage: Pick<Storage, 'getItem'>): boolean {
  try { return storage.getItem(PHONE_THREAD_PULLS_KEY) !== 'off'; }
  catch { return true; }
}

export function savePhoneThreadPulls(storage: Pick<Storage, 'setItem'>, shown: boolean): boolean {
  try { storage.setItem(PHONE_THREAD_PULLS_KEY, shown ? 'on' : 'off'); return true; }
  catch { return false; }
}

export const PHONE_THINKING_KEY = 'apex-deck.phone.thinking-indicator.v1';

/** The phone's own busy-shape choice; older phones fall back to the silver sphere. */
export function loadPhoneThinkingIndicator(storage: Pick<Storage, 'getItem'>): ThinkingIndicator {
  try { return readThinkingIndicator(JSON.parse(storage.getItem(PHONE_THINKING_KEY) ?? 'null')); }
  catch { return DEFAULT_THINKING_INDICATOR; }
}

export function savePhoneThinkingIndicator(storage: Pick<Storage, 'setItem'>, value: ThinkingIndicator): boolean {
  try { storage.setItem(PHONE_THINKING_KEY, JSON.stringify(value)); return true; }
  catch { return false; }
}

export const PHONE_APPEARANCE_KEY = 'apex-deck.phone.appearance.v1';

export function loadPhoneAppearance(storage: Pick<Storage, 'getItem'>): AppearanceSettings {
  try { return readAppearance(JSON.parse(storage.getItem(PHONE_APPEARANCE_KEY) ?? 'null')); }
  catch { return defaultAppearanceSettings(); }
}

/** A failed save leaves the current preview usable, and lets the UI explain it. */
export function savePhoneAppearance(storage: Pick<Storage, 'setItem'>, value: AppearanceSettings): boolean {
  try { storage.setItem(PHONE_APPEARANCE_KEY, JSON.stringify(value)); return true; }
  catch { return false; }
}

/** Same palette as the Mac, with cleanup when returning to Classic. */
export function applyPhoneTheme(root: Pick<HTMLElement, 'dataset' | 'style'>, values: AppearanceValues): () => void {
  return applyAppearance(root, values);
}

export interface PhoneTransparency {
  getTransparency(): Promise<{ reduced: boolean }>;
  addListener(name: 'transparencyChanged', listener: (value: { reduced: boolean }) => void): Promise<{ remove(): Promise<void> }>;
}

/** WKWebView does not expose the iOS transparency preference through CSS. */
export function watchPhoneTransparency(native: PhoneTransparency, update: (reduced: boolean) => void): () => void {
  let live = true;
  let revision = 0;
  let listener: { remove(): Promise<void> } | undefined;
  void native.addListener('transparencyChanged', value => {
    revision++;
    if (live) update(value.reduced);
  }).then(async handle => {
    if (!live) { await handle.remove(); return; }
    listener = handle;
    const before = revision;
    const initial = await native.getTransparency();
    if (live && before === revision) update(initial.reduced);
  }).catch(() => { /* The editor's Flat surfaces switch remains available. */ });
  return () => { live = false; void listener?.remove().catch(() => {}); };
}
