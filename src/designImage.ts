// Helpers for embedding local images into Design artboards as self-contained
// data URIs. Artboard iframes enforce `img-src data: blob:` and offline export
// blocks non-data requests, so local filesystem paths cannot render directly.

/** Matches crates/apex-host/src/design_files.rs (4 MiB per artboard file). */
export const DESIGN_ARTBOARD_MAX_BYTES = 4 * 1024 * 1024;
/** Leave headroom inside the 4 MiB cap after ~33% base64 overhead and markup. */
export const DESIGN_IMAGE_MAX_BYTES = 2_500_000;
const ARTBOARD_BUDGET_BYTES = DESIGN_ARTBOARD_MAX_BYTES - 128 * 1024;

export const IMAGE_STYLE_PROPERTIES = new Set(["background-image", "mask-image"]);

const EXTENSION_MIME: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  webp: "image/webp",
  gif: "image/gif",
  svg: "image/svg+xml",
  avif: "image/avif",
  ico: "image/x-icon",
  bmp: "image/bmp",
};

const DATA_IMAGE_RE = /^data:image\/([a-z0-9.+-]+)(?:;[^,]*)?,/i;
const SINGLE_CSS_URL_RE = /^\s*url\(\s*(?:"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)'|([^)\s]+))\s*\)\s*$/i;
const ANY_CSS_URL_RE = /url\(\s*(?:"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)'|([^)\s]+))\s*\)/i;
const THEME_IMAGE_NAME_RE =
  /(?:^|-)(?:image|img|photo|avatar|logo|icon|banner|cover|poster|backdrop|wallpaper|pattern|texture)(?:-|$)/i;
const THEME_NON_IMAGE_SUFFIX_RE =
  /(?:^|-)(?:color|colour|tint|size|width|height|radius|gap|padding|margin|opacity|alpha|position|repeat|fit|scale|blur|shadow|border|filter|blend|offset|duration|delay|count|index|z)(?:-|$)/i;

export function isImageStyleProperty(property: string): boolean {
  return IMAGE_STYLE_PROPERTIES.has(property);
}

/** Detect Theme CSS custom properties that hold or name an image asset. */
export function isImageThemeVariable(name: string, value: string): boolean {
  if (ANY_CSS_URL_RE.test(value) || DATA_IMAGE_RE.test(value.trim())) return true;
  if (value.trim() !== "") return false;
  return THEME_IMAGE_NAME_RE.test(name) && !THEME_NON_IMAGE_SUFFIX_RE.test(name);
}

export function escapeCssUrl(url: string): string {
  return url.replaceAll("\\", "\\\\").replaceAll('"', '\\"').replace(/[\r\n]/g, "");
}

function unescapeCssUrl(raw: string): string {
  return raw.replace(/\\(.)/g, "$1");
}

/** Extract a safe `data:image/...` URI from an attribute value or CSS `url(...)`. */
export function extractImageDataUrl(value: string, cssUrl: boolean): string | null {
  const trimmed = value.trim();
  if (!trimmed) return null;
  if (!cssUrl) return DATA_IMAGE_RE.test(trimmed) ? trimmed : null;
  const match = trimmed.match(ANY_CSS_URL_RE);
  if (!match) return null;
  const inner = unescapeCssUrl((match[1] ?? match[2] ?? match[3] ?? "").trim());
  return DATA_IMAGE_RE.test(inner) ? inner : null;
}

/** True when the entire field value is an embedded `data:image/...` (optionally
 * wrapped in CSS `url(...)`), so the UI can show a compact summary instead of
 * stuffing hundreds of kilobytes of base64 into a single-line text input. */
export function isStandaloneEmbeddedImage(value: string, cssUrl: boolean): boolean {
  const trimmed = value.trim();
  if (!trimmed) return false;
  if (!cssUrl) return DATA_IMAGE_RE.test(trimmed);
  const match = trimmed.match(SINGLE_CSS_URL_RE);
  if (!match) return false;
  const inner = unescapeCssUrl((match[1] ?? match[2] ?? match[3] ?? "").trim());
  return DATA_IMAGE_RE.test(inner);
}

export function formatImageValue(dataUrl: string, cssUrl: boolean): string {
  return cssUrl ? `url("${escapeCssUrl(dataUrl)}")` : dataUrl;
}

export function describeEmbeddedImage(dataUrl: string): string {
  const match = dataUrl.trim().match(DATA_IMAGE_RE);
  const subtype = (match?.[1] ?? "image").toLowerCase();
  const label =
    subtype === "svg+xml"
      ? "SVG"
      : subtype === "jpeg"
        ? "JPEG"
        : subtype === "x-icon" || subtype === "vnd.microsoft.icon"
          ? "ICO"
          : subtype.toUpperCase();
  const comma = dataUrl.indexOf(",");
  const payload = comma >= 0 ? dataUrl.slice(comma + 1) : "";
  const isBase64 = comma >= 0 && /;base64$/i.test(dataUrl.slice(0, comma));
  const bytes = isBase64 ? Math.round((payload.length * 3) / 4) : payload.length;
  const size =
    bytes >= 1024 * 1024
      ? `${(bytes / (1024 * 1024)).toFixed(1)} MB`
      : bytes >= 1024
        ? `${Math.round(bytes / 1024)} KB`
        : `${bytes} B`;
  return `Embedded ${label} · ${size}`;
}

export function resolveImageMime(file: { name: string; type: string }): string | null {
  const rawType = file.type.trim().toLowerCase();
  if (rawType.startsWith("image/")) return rawType;
  const ext = file.name.split(".").pop()?.toLowerCase() ?? "";
  return EXTENSION_MIME[ext] ?? null;
}

export function validateImageFile(
  file: { name: string; type: string; size: number },
  currentArtboardBytes = 0,
  replacedValueBytes = 0,
): string | null {
  if (!resolveImageMime(file)) {
    return "Choose an image file (PNG, JPEG, WebP, GIF, SVG, or AVIF).";
  }
  if (!Number.isFinite(file.size) || file.size <= 0) {
    return "That image file is empty.";
  }
  if (file.size > DESIGN_IMAGE_MAX_BYTES) {
    return "Image is too large for an artboard (max 2.5 MB).";
  }
  const projectedDataUrlBytes = Math.ceil(file.size / 3) * 4 + 64;
  const projectedArtboard =
    Math.max(0, currentArtboardBytes - Math.max(0, replacedValueBytes)) + projectedDataUrlBytes;
  if (projectedArtboard > ARTBOARD_BUDGET_BYTES) {
    return "Adding this image would exceed the 4 MB artboard save limit.";
  }
  return null;
}

export function readImageAsDataUrl(file: File): Promise<string> {
  const mime = resolveImageMime(file);
  if (!mime) {
    return Promise.reject(new Error("Choose an image file (PNG, JPEG, WebP, GIF, SVG, or AVIF)."));
  }
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error("Could not read that image file."));
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      if (!result.startsWith("data:")) {
        reject(new Error("Could not encode that image file."));
        return;
      }
      if (DATA_IMAGE_RE.test(result)) {
        resolve(result);
        return;
      }
      // Normalize missing/generic MIME (e.g. data:application/octet-stream;base64,...)
      // when the filename had a known image extension.
      const comma = result.indexOf(",");
      if (comma < 0) {
        reject(new Error("Could not encode that image file."));
        return;
      }
      const base64 = /;base64$/i.test(result.slice(0, comma)) ? ";base64" : "";
      resolve(`data:${mime}${base64}${result.slice(comma)}`);
    };
    reader.readAsDataURL(file);
  });
}
