// Platform capability gates for phone features whose native backing or host
// configuration is not yet enabled on Android.

export type CapabilityEnv = {
  Capacitor?: {
    getPlatform?: () => string;
    isNativePlatform?: () => boolean;
    Plugins?: Record<string, unknown>;
  };
};

function resolveEnv(env?: CapabilityEnv): CapabilityEnv {
  return env ?? (globalThis as unknown as CapabilityEnv);
}

/**
 * Returns the active Capacitor platform name (`"android"`, `"ios"`, `"web"`, ...).
 * Defaults to `"web"` when running outside Capacitor or in unit tests that do not
 * mock `getPlatform()`.
 */
export function phonePlatform(env?: CapabilityEnv): string {
  const platform = resolveEnv(env).Capacitor?.getPlatform?.();
  return typeof platform === "string" && platform.length > 0 ? platform : "web";
}

/**
 * Push notification registration is disabled on Android until Firebase config
 * (`google-services.json`) and explicit FCM host registration are configured.
 * iOS APNs and legacy test mocks without `getPlatform()` remain enabled when the
 * `PushNotifications` plugin is present.
 */
export function isPushAvailable(env?: CapabilityEnv): boolean {
  const current = resolveEnv(env);
  if (phonePlatform(current) === "android") return false;
  return Boolean(current.Capacitor?.Plugins?.PushNotifications);
}

/**
 * On Android, dictation must use a native plugin so permissions and local-only
 * speech promises are enforced. Do not fall back to browser Web Speech APIs
 * inside Android WebView.
 */
export function isSpeechRecognitionNativeOnly(env?: CapabilityEnv): boolean {
  return phonePlatform(env) === "android";
}

/**
 * Live two-way voice calls are hidden on Android until `RECORD_AUDIO` permission
 * and WebView microphone capture consent are implemented and verified.
 */
export function isVoiceCallAvailable(env?: CapabilityEnv): boolean {
  return phonePlatform(env) !== "android";
}
