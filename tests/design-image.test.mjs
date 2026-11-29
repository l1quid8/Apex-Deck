import test from "node:test";
import assert from "node:assert/strict";
import {
  DESIGN_ARTBOARD_MAX_BYTES,
  DESIGN_IMAGE_MAX_BYTES,
  describeEmbeddedImage,
  escapeCssUrl,
  extractImageDataUrl,
  formatImageValue,
  isImageStyleProperty,
  isImageThemeVariable,
  isStandaloneEmbeddedImage,
  resolveImageMime,
  validateImageFile,
} from "../src/designImage.ts";
import { projectRelativePath } from "../src/apexAgentModel.ts";

const TINY_PNG =
  "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

test("identifies CSS image properties and Theme image variables cleanly", () => {
  assert.equal(isImageStyleProperty("background-image"), true);
  assert.equal(isImageStyleProperty("mask-image"), true);
  assert.equal(isImageStyleProperty("background-color"), false);
  assert.equal(isImageStyleProperty("background-size"), false);

  assert.equal(isImageThemeVariable("--hero-image", ""), true);
  assert.equal(isImageThemeVariable("--brand-logo", ""), true);
  assert.equal(isImageThemeVariable("--card-backdrop", ""), true);
  assert.equal(isImageThemeVariable("--any-var", `url("${TINY_PNG}")`), true);
  assert.equal(isImageThemeVariable("--any-var", TINY_PNG), true);

  assert.equal(isImageThemeVariable("--image-radius", ""), false);
  assert.equal(isImageThemeVariable("--icon-color", ""), false);
  assert.equal(isImageThemeVariable("--logo-width", ""), false);
  assert.equal(isImageThemeVariable("--accent", ""), false);
  assert.equal(isImageThemeVariable("--hero-image", "linear-gradient(#000, #fff)"), false);
});

test("extracts, formats, escapes, and describes embedded data:image URIs", () => {
  assert.equal(extractImageDataUrl(TINY_PNG, false), TINY_PNG);
  assert.equal(isStandaloneEmbeddedImage(TINY_PNG, false), true);
  assert.equal(extractImageDataUrl("https://example.com/a.png", false), null);
  assert.equal(extractImageDataUrl("javascript:alert(1)", false), null);

  const cssWrapped = formatImageValue(TINY_PNG, true);
  assert.equal(cssWrapped, `url("${TINY_PNG}")`);
  assert.equal(extractImageDataUrl(cssWrapped, true), TINY_PNG);
  assert.equal(isStandaloneEmbeddedImage(cssWrapped, true), true);
  assert.equal(extractImageDataUrl(`url('${TINY_PNG}')`, true), TINY_PNG);
  assert.equal(extractImageDataUrl(`url(${TINY_PNG})`, true), TINY_PNG);

  const layered = `linear-gradient(#0004, #0004), url("${TINY_PNG}")`;
  assert.equal(extractImageDataUrl(layered, true), TINY_PNG);
  assert.equal(isStandaloneEmbeddedImage(layered, true), false);
  assert.equal(extractImageDataUrl("linear-gradient(red, blue)", true), null);

  assert.equal(escapeCssUrl('a"b\\c\nd'), 'a\\"b\\\\cd');
  assert.match(describeEmbeddedImage(TINY_PNG), /^Embedded PNG · \d+ B$/);
  assert.match(describeEmbeddedImage("data:image/svg+xml;base64,PHN2Zz48L3N2Zz4="), /^Embedded SVG · \d+ B$/);
});

test("validates image file type, empty files, and artboard save budget", () => {
  assert.equal(resolveImageMime({ name: "photo.png", type: "image/png" }), "image/png");
  assert.equal(resolveImageMime({ name: "vector.svg", type: "" }), "image/svg+xml");
  assert.equal(resolveImageMime({ name: "notes.txt", type: "text/plain" }), null);

  assert.equal(validateImageFile({ name: "ok.png", type: "image/png", size: 1024 }, 5000, 0), null);
  assert.match(
    validateImageFile({ name: "doc.pdf", type: "application/pdf", size: 1024 }, 0, 0) ?? "",
    /Choose an image file/,
  );
  assert.match(
    validateImageFile({ name: "empty.png", type: "image/png", size: 0 }, 0, 0) ?? "",
    /empty/i,
  );
  assert.match(
    validateImageFile({ name: "huge.png", type: "image/png", size: DESIGN_IMAGE_MAX_BYTES + 1 }, 0, 0) ?? "",
    /max 2\.5 MB/,
  );
  // Replacing an existing large image reclaims its bytes before checking the 4 MB artboard budget.
  assert.equal(
    validateImageFile({ name: "next.png", type: "image/png", size: 1_500_000 }, 2_500_000, 2_000_000),
    null,
  );
  assert.match(
    validateImageFile({ name: "second.png", type: "image/png", size: 1_500_000 }, DESIGN_ARTBOARD_MAX_BYTES - 500_000, 0) ?? "",
    /4 MB artboard save limit/,
  );
});

test("projectRelativePath converts picked files inside a project and rejects outside paths", () => {
  assert.equal(projectRelativePath("/Users/tyler/app", "/Users/tyler/app/src/index.ts"), "src/index.ts");
  assert.equal(projectRelativePath("/Users/tyler/app/", "/Users/tyler/app/README.md"), "README.md");
  // Sibling directory sharing a prefix must never match.
  assert.equal(projectRelativePath("/Users/tyler/app", "/Users/tyler/app-2/src/index.ts"), null);
  assert.equal(projectRelativePath("/Users/tyler/app", "/Users/tyler/other/file.ts"), null);
  assert.equal(projectRelativePath("/Users/tyler/app", "/Users/tyler/app/../secret.env"), null);
  assert.equal(projectRelativePath(null, "/Users/tyler/app/file.ts"), null);
  // Windows paths normalize separators and compare drive/path case-insensitively.
  assert.equal(
    projectRelativePath("C:\\Users\\Tyler\\App\\", "c:\\users\\tyler\\app\\docs\\spec.md"),
    "docs/spec.md",
  );
  assert.equal(
    projectRelativePath("C:\\Users\\Tyler\\App", "C:\\Users\\Tyler\\App2\\spec.md"),
    null,
  );
});
