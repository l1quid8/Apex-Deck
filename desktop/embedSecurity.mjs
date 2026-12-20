// Security policy helpers for embedded media frames and remote media in
// Electron windows. Kept pure here so desktop/main.mjs stays thin and every
// decision is directly unit-tested alongside electron-shell tests.

export const EMBED_FRAME_ORIGINS = new Set([
  'https://www.youtube-nocookie.com',
  'https://open.spotify.com',
  'https://player.vimeo.com',
  'https://w.soundcloud.com',
  'https://embed.music.apple.com',
]);

/** Static HTTPS referrer sent for YouTube embeds loaded from Electron's app://
 *  origin so YouTube does not reject the player with Error 153. */
export const YOUTUBE_EMBED_REFERER = 'https://apexdeck.app/';

/** `scheme://host`; URL's own `origin` is "null" for custom schemes like app:. */
export function originOf(url) {
  try {
    const parsed = new URL(url);
    return `${parsed.protocol}//${parsed.host}`;
  } catch {
    return '';
  }
}

/** Whether a permission request on the default Electron session came from the
 *  trusted Deck main frame (never from a child iframe or docked/unknown page). */
export function isTrustedUiPermissionRequest({ isDeckWindow, contentsUrl, details, uiOrigins }) {
  if (!isDeckWindow) return false;
  if (!uiOrigins.has(originOf(contentsUrl))) return false;
  if (details?.isMainFrame === false) return false;
  if (typeof details?.requestingUrl === 'string' && details.requestingUrl.length > 0) {
    if (!uiOrigins.has(originOf(details.requestingUrl))) return false;
  }
  return true;
}

/** Whether a `setDisplayMediaRequestHandler` request on the default Electron
 *  session came from a trusted Deck main frame with an explicit user gesture.
 *  Blocks subframes, unknown origins, non-gesture requests, and audio loopback. */
export function isTrustedDisplayMediaRequest({ isDeckWindow, contentsUrl, request, uiOrigins }) {
  if (!isDeckWindow) return false;
  if (!request || request.userGesture !== true) return false;
  if (request.audioRequested === true) return false;
  if (request.videoRequested === false) return false;
  if (request.frame) {
    if (request.frame.parent != null) return false;
    if (!uiOrigins.has(originOf(request.frame.url))) return false;
  }
  if (!uiOrigins.has(originOf(contentsUrl))) return false;
  return true;
}

/** Synchronous permission check handler for the default Electron session.
 *  All subframe / third-party origin permission checks are denied. */
export function allowPermissionCheck({ isDeckWindow, contentsUrl, permission, requestingOrigin, details, uiOrigins }) {
  if (!isDeckWindow) return false;
  if (!uiOrigins.has(originOf(contentsUrl))) return false;
  if (details?.isMainFrame === false) return false;
  if (!uiOrigins.has(originOf(requestingOrigin))) return false;
  if (permission === 'clipboard-sanitized-write') return true;
  if (permission === 'media') return details?.mediaType !== 'video';
  return false;
}

/** Whether a Deck window's `setWindowOpenHandler` may forward `url` to the
 *  system browser. Always returns `{ action: 'deny' }` in main; this decides
 *  only whether `openExternally(url)` is allowed, blocking subframe popups. */
export function allowWindowOpenExternal({ url, referrerUrl, uiOrigins }) {
  try {
    const parsed = new URL(url);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return false;
  } catch {
    return false;
  }
  // Deck's own main-frame `window.open(..., 'noopener,noreferrer')` omits
  // referrerUrl; a cross-origin iframe carries its own referrer origin.
  if (typeof referrerUrl === 'string' && referrerUrl.length > 0) {
    return uiOrigins.has(originOf(referrerUrl));
  }
  return true;
}

/** Decide what to do on `will-frame-navigate` for a Deck BrowserWindow.
 *  Returns 'allow' or 'deny'. Main-frame navigation outside `uiOrigins` is
 *  always denied; direct child frames may load only `about:` (artifacts),
 *  `uiOrigins` (AppearancePreview), or the explicit provider embed origins. */
export function decideFrameNavigation({ url, isMainFrame, isTopLevelSubframe, uiOrigins }) {
  if (typeof url !== 'string' || !url) return 'deny';
  if (isMainFrame) {
    return uiOrigins.has(originOf(url)) ? 'allow' : 'deny';
  }
  if (url === 'about:blank' || url === 'about:srcdoc') return 'allow';
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    return 'deny';
  }
  if (isTopLevelSubframe) {
    const origin = `${parsed.protocol}//${parsed.host}`;
    if (uiOrigins.has(origin)) return 'allow';
    if (parsed.protocol === 'https:' && EMBED_FRAME_ORIGINS.has(origin)) return 'allow';
    return 'deny';
  }
  // Nested subframes inside a provider frame (e.g. player internals) may use
  // https only — never app://, file://, http://, javascript:, data:, or blob:.
  return parsed.protocol === 'https:' ? 'allow' : 'deny';
}

/** Whether `will-navigate` on a Deck main frame should open the target URL in
 *  the external browser after blocking in-window navigation. Never forwards
 *  navigation attempts initiated by a cross-origin or child frame.
 *
 *  In Electron, `event.initiator` is `WebFrameMain | null | undefined`, not a
 *  string; verify both frame identity (`mainFrame`, `parent === null`) and the
 *  initiating frame's URL origin. */
export function allowMainNavigationExternal({ url, initiator, mainFrame, uiOrigins }) {
  if (uiOrigins.has(originOf(url))) return false;
  try {
    const parsed = new URL(url);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return false;
  } catch {
    return false;
  }
  if (initiator == null) return true;
  if (typeof initiator === 'string') {
    return initiator.length === 0 || uiOrigins.has(originOf(initiator));
  }
  if (typeof initiator === 'object') {
    if (mainFrame != null && initiator !== mainFrame) return false;
    if (initiator.parent != null) return false;
    return typeof initiator.url === 'string' && uiOrigins.has(originOf(initiator.url));
  }
  return false;
}

/** Return the Referer header value to inject when Electron's app:// origin
 *  requests a YouTube embed, or null to leave headers untouched. */
export function youtubeEmbedReferer(requestUrl, currentReferer, uiOrigins) {
  let parsed;
  try {
    parsed = new URL(requestUrl);
  } catch {
    return null;
  }
  if (parsed.protocol !== 'https:') return null;
  if (parsed.hostname !== 'www.youtube-nocookie.com' && parsed.hostname !== 'www.youtube.com') return null;
  if (!parsed.pathname.startsWith('/embed/')) return null;
  if (!currentReferer || currentReferer.startsWith('app://') || uiOrigins.has(originOf(currentReferer))) {
    // Only override missing or custom-scheme (app://) referers; real http(s)
    // dev origins already carry a valid HTTP Referer via strict-origin-when-cross-origin.
    if (!currentReferer || currentReferer.startsWith('app://')) return YOUTUBE_EMBED_REFERER;
  }
  return null;
}
