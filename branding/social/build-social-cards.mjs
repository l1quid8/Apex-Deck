#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "../..");
const vectorsDir = path.join(repoRoot, "branding/macos/Vectors");

const rawLogoDarkSvg = fs.readFileSync(path.join(vectorsDir, "LogoHorizontalDark.svg"), "utf8");
const rawLogoLightSvg = fs.readFileSync(path.join(vectorsDir, "LogoHorizontalLight.svg"), "utf8");

// Tighten viewBox to exact ink bounds (41..1368, 40..320) so the lockup centers optically.
const tightenViewBox = (svg) =>
  svg.replace(
    'width="1440" height="360" viewBox="0 0 1440 360"',
    'width="1327" height="280" viewBox="41 40 1327 280"'
  );

const logoDarkSvg = tightenViewBox(rawLogoDarkSvg);
const logoLightSvg = tightenViewBox(rawLogoLightSvg);

function buildHtml({ theme, showSafeZone = false }) {
  const isDark = theme === "dark";
  const logoSvg = isDark ? logoDarkSvg : logoLightSvg;

  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<style>
  * {
    box-sizing: border-box;
    margin: 0;
    padding: 0;
  }

  html, body {
    width: 1280px;
    height: 640px;
    overflow: hidden;
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Display", "Helvetica Neue", sans-serif;
    -webkit-font-smoothing: antialiased;
    text-rendering: geometricPrecision;
  }

  .card {
    position: relative;
    width: 1280px;
    height: 640px;
    background: ${isDark ? "#04130E" : "#F5FCF8"};
    color: ${isDark ? "#F5FCF8" : "#04130E"};
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
  }

  /* Subtle 32-bit pixel grid echoing Approved-32bit-Logo.png */
  .pixel-grid {
    position: absolute;
    inset: 0;
    background-image:
      linear-gradient(to right, ${isDark ? "rgba(61, 239, 145, 0.055)" : "rgba(4, 19, 14, 0.042)"} 1px, transparent 1px),
      linear-gradient(to bottom, ${isDark ? "rgba(30, 215, 238, 0.05)" : "rgba(4, 19, 14, 0.042)"} 1px, transparent 1px);
    background-size: 20px 20px;
    mask-image: radial-gradient(ellipse 82% 84% at 50% 48%, rgba(0, 0, 0, 0.95) 0%, rgba(0, 0, 0, 0.45) 68%, transparent 100%);
    -webkit-mask-image: radial-gradient(ellipse 82% 84% at 50% 48%, rgba(0, 0, 0, 0.95) 0%, rgba(0, 0, 0, 0.45) 68%, transparent 100%);
  }

  /* Ambient dual brand glows */
  .glow-mint {
    position: absolute;
    width: 760px;
    height: 460px;
    left: 110px;
    top: -130px;
    background: radial-gradient(ellipse at center, ${isDark ? "rgba(61, 239, 145, 0.16)" : "rgba(61, 239, 145, 0.13)"} 0%, transparent 68%);
    pointer-events: none;
  }

  .glow-cyan {
    position: absolute;
    width: 780px;
    height: 460px;
    right: 80px;
    bottom: -150px;
    background: radial-gradient(ellipse at center, ${isDark ? "rgba(30, 215, 238, 0.14)" : "rgba(30, 215, 238, 0.12)"} 0%, transparent 68%);
    pointer-events: none;
  }

  /* Full-bleed top/bottom hairline accent (decorative only; outside safe zone) */
  .edge-bar-top {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    height: 4px;
    background: linear-gradient(90deg, rgba(61, 239, 145, 0) 0%, #3DEF91 28%, #1ED7EE 72%, rgba(30, 215, 238, 0) 100%);
    opacity: ${isDark ? "0.9" : "0.95"};
  }

  /* Safe content zone: strictly inside 80px border (1120x480) with extra inner cushion */
  .content {
    position: relative;
    z-index: 2;
    width: 1060px;
    height: 452px;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    text-align: center;
  }

  .logo-wrap {
    width: 694px;
    height: 146px;
    display: flex;
    align-items: center;
    justify-content: center;
    margin-bottom: 34px;
    filter: ${isDark
      ? "drop-shadow(0 0 22px rgba(61, 239, 145, 0.20)) drop-shadow(0 6px 18px rgba(30, 215, 238, 0.14))"
      : "drop-shadow(0 4px 12px rgba(8, 127, 85, 0.10))"};
  }

  .logo-wrap svg {
    width: 100%;
    height: 100%;
    display: block;
    shape-rendering: crispEdges;
  }

  .headline {
    font-size: 46px;
    font-weight: 700;
    line-height: 1.14;
    letter-spacing: -0.025em;
    color: ${isDark ? "#F5FCF8" : "#04130E"};
    margin-bottom: 18px;
  }

  .subtitle {
    max-width: 820px;
    font-size: 23px;
    font-weight: 450;
    line-height: 1.44;
    letter-spacing: -0.01em;
    color: ${isDark ? "#A9C8BC" : "#284A3E"};
    margin-bottom: 34px;
  }

  .pills {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 14px;
    flex-wrap: nowrap;
  }

  .pill {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    padding: 10px 18px;
    border-radius: 8px;
    font-family: "SF Mono", Menlo, monospace;
    font-size: 16px;
    font-weight: 500;
    letter-spacing: 0.01em;
    color: ${isDark ? "#DCF5EA" : "#08291F"};
    background: ${isDark ? "rgba(10, 32, 24, 0.84)" : "rgba(255, 255, 255, 0.86)"};
    border: 1px solid ${isDark ? "rgba(61, 239, 145, 0.24)" : "rgba(8, 127, 85, 0.22)"};
    box-shadow: ${isDark
      ? "inset 0 1px 0 rgba(245, 252, 248, 0.05), 0 4px 14px rgba(0, 0, 0, 0.28)"
      : "0 2px 10px rgba(4, 19, 14, 0.05)"};
  }

  .pill.cyan {
    border-color: ${isDark ? "rgba(30, 215, 238, 0.26)" : "rgba(8, 106, 145, 0.22)"};
  }

  .px-dot {
    width: 8px;
    height: 8px;
    display: inline-block;
    flex-shrink: 0;
  }

  .px-dot.mint {
    background: ${isDark ? "#3DEF91" : "#087F55"};
    box-shadow: ${isDark ? "0 0 8px rgba(61, 239, 145, 0.65)" : "none"};
  }

  .px-dot.cyan {
    background: ${isDark ? "#1ED7EE" : "#086A91"};
    box-shadow: ${isDark ? "0 0 8px rgba(30, 215, 238, 0.65)" : "none"};
  }

  /* Subtle pixel-stepped corner ticks inside the safe zone */
  .corner {
    position: absolute;
    width: 24px;
    height: 24px;
    pointer-events: none;
    z-index: 2;
    opacity: ${isDark ? "0.42" : "0.35"};
  }
  .corner::before,
  .corner::after {
    content: "";
    position: absolute;
    background: ${isDark ? "#3DEF91" : "#087F55"};
  }
  .corner.tl { top: 88px; left: 88px; }
  .corner.tl::before { top: 0; left: 0; width: 20px; height: 2px; }
  .corner.tl::after { top: 0; left: 0; width: 2px; height: 20px; }

  .corner.tr { top: 88px; right: 88px; }
  .corner.tr::before { top: 0; right: 0; width: 20px; height: 2px; }
  .corner.tr::after { top: 0; right: 0; width: 2px; height: 20px; }

  .corner.bl { bottom: 88px; left: 88px; }
  .corner.bl::before { bottom: 0; left: 0; width: 20px; height: 2px; background: ${isDark ? "#1ED7EE" : "#086A91"}; }
  .corner.bl::after { bottom: 0; left: 0; width: 2px; height: 20px; background: ${isDark ? "#1ED7EE" : "#086A91"}; }

  .corner.br { bottom: 88px; right: 88px; }
  .corner.br::before { bottom: 0; right: 0; width: 20px; height: 2px; background: ${isDark ? "#1ED7EE" : "#086A91"}; }
  .corner.br::after { bottom: 0; right: 0; width: 2px; height: 20px; background: ${isDark ? "#1ED7EE" : "#086A91"}; }

  /* Optional debug safe-zone overlay matching GitHub's 40pt (80px) template */
  .safe-zone-overlay {
    position: absolute;
    inset: 0;
    z-index: 10;
    pointer-events: none;
    border-top: 80px solid rgba(255, 0, 48, 0.16);
    border-bottom: 80px solid rgba(255, 0, 48, 0.16);
    border-left: 80px solid rgba(255, 0, 48, 0.16);
    border-right: 80px solid rgba(255, 0, 48, 0.16);
  }
  .safe-zone-overlay::after {
    content: "";
    position: absolute;
    inset: -2px;
    border: 2px solid #C81E2B;
  }
</style>
</head>
<body>
  <main class="card">
    <div class="pixel-grid"></div>
    <div class="glow-mint"></div>
    <div class="glow-cyan"></div>
    <div class="edge-bar-top"></div>

    <div class="corner tl"></div>
    <div class="corner tr"></div>
    <div class="corner bl"></div>
    <div class="corner br"></div>

    <section class="content">
      <div class="logo-wrap">
        ${logoSvg}
      </div>
      <h1 class="headline">Run coding agents side by side</h1>
      <p class="subtitle">Multi-model group chats, named assistants, terminals, and an iPhone companion — open source on your own machines.</p>
      <div class="pills">
        <span class="pill"><span class="px-dot mint"></span>macOS · Windows 11 · Linux</span>
        <span class="pill cyan"><span class="px-dot cyan"></span>iPhone App</span>
        <span class="pill"><span class="px-dot mint"></span>Standalone CLI</span>
        <span class="pill cyan"><span class="px-dot cyan"></span>MIT Open Source</span>
      </div>
    </section>

    ${showSafeZone ? '<div class="safe-zone-overlay"></div>' : ""}
  </main>
</body>
</html>`;
}

async function main() {
  const browser = await chromium.launch({
    executablePath: "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    args: ["--window-size=1280,640", "--hide-scrollbars"],
  });

  try {
    const context = await browser.newContext({
      viewport: { width: 1280, height: 640 },
      deviceScaleFactor: 1,
    });
    const page = await context.newPage();

    const safeZoneArgIndex = process.argv.indexOf("--safe-zone");
    const safeZoneOut = safeZoneArgIndex >= 0 ? process.argv[safeZoneArgIndex + 1] : null;

    const outputs = [
      {
        file: path.join(__dirname, "repository-open-graph.png"),
        theme: "dark",
        showSafeZone: false,
      },
      {
        file: path.join(__dirname, "repository-open-graph-light.png"),
        theme: "light",
        showSafeZone: false,
      },
      ...(safeZoneOut
        ? [
            {
              file: path.resolve(safeZoneOut),
              theme: "dark",
              showSafeZone: true,
            },
          ]
        : []),
    ];

    for (const out of outputs) {
      fs.mkdirSync(path.dirname(out.file), { recursive: true });
      await page.setContent(buildHtml(out), { waitUntil: "load" });
      await page.evaluate(
        () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
      );
      await page.screenshot({
        path: out.file,
        clip: { x: 0, y: 0, width: 1280, height: 640 },
      });
      console.log("Wrote:", out.file);
    }
  } finally {
    await browser.close();
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
