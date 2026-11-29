import { BrowserWindow, session } from 'electron';
import { randomUUID } from 'node:crypto';
import { frameDocument } from '../shared/artifactFrame.mjs';
import { beginPdfExport } from './pdfExport.mjs';

const documentURL = 'https://design-export.invalid/';

export async function renderDesignExport(source, format, width, height) {
  if (!['png', 'jpeg', 'pdf'].includes(format) || typeof source !== 'string' || Buffer.byteLength(source) > 4 * 1024 * 1024 ||
      ![width, height].every(n => Number.isInteger(n) && n >= 1 && n <= 8000) || width * height > 32_000_000) {
    throw new Error('Unsupported format or artboard exceeds the export size limit.');
  }
  const ses = session.fromPartition('design-export-' + randomUUID(), { cache: false });
  // Serve only the trusted wrapper. Authored markup and scripts run inside its
  // opaque sandboxed child with the same CSP as the Design canvas.
  // Keep the srcdoc inert until its iframe has its final viewport. Authored
  // scripts may read innerWidth and innerHeight during their very first task.
  const wrapper = frameDocument('html', source).replace(' srcdoc="', ' data-artboard="');
  const printURL = documentURL + 'print';
  const imageURL = documentURL + 'pixels';
  let snapshot;
  ses.protocol.handle('https', request => {
    if (request.url === imageURL && snapshot) return new Response(snapshot, { headers: { 'Content-Type': 'image/png' } });
    let document;
    if (request.url === documentURL) document = wrapper;
    if (request.url === printURL && snapshot) document = `<!doctype html><meta charset="utf-8">
      <meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src 'self'; style-src 'unsafe-inline'">
      <style>@page{size:${width}px ${height}px;margin:0}html,body{margin:0}img{display:block;width:${width}px;height:${height}px}</style>
      <img src="/pixels">`;
    return document ? new Response(document, { headers: { 'Content-Type': 'text/html; charset=utf-8' } }) : Response.error();
  });
  ses.webRequest.onBeforeRequest((request, callback) => {
    callback({ cancel: ![documentURL, printURL, imageURL].includes(request.url) && !request.url.startsWith('data:') });
  });
  ses.setPermissionRequestHandler((_contents, _permission, callback) => callback(false));
  ses.setPermissionCheckHandler(() => false);
  const block = event => event.preventDefault();
  ses.on('will-download', block);

  const win = new BrowserWindow({ show: false, paintWhenInitiallyHidden: true, webPreferences: {
    session: ses, sandbox: true, contextIsolation: true, nodeIntegration: false, webSecurity: true,
    backgroundThrottling: false, offscreen: true, disableDialogs: true, devTools: false,
  } });
  const contents = win.webContents;
  contents.setWebRTCIPHandlingPolicy('disable_non_proxied_udp');
  contents.setWindowOpenHandler(() => ({ action: 'deny' }));
  contents.on('will-navigate', block);
  contents.on('will-redirect', block);
  contents.on('will-attach-webview', block);
  const job = beginPdfExport();
  async function render() {
    // Chromium needs an initialized renderer before it can emulate the viewport.
    await win.loadURL('about:blank');
    const debuggerAPI = contents.debugger;
    debuggerAPI.attach('1.3');
    // An emulated viewport gives CSS the full board dimensions even when the
    // board is larger than the monitor, independently of Retina scaling.
    await debuggerAPI.sendCommand('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
    await win.loadURL(documentURL);
    await contents.executeJavaScript(`(async () => {
      const frame = document.querySelector('iframe');
      frame.style.width = '${width}px';
      frame.style.height = '${height}px';
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const loaded = new Promise(resolve => frame.addEventListener('load', resolve, {once: true}));
      frame.srcdoc = frame.dataset.artboard;
      frame.removeAttribute('data-artboard');
      await loaded;
    })()`);
    const board = contents.mainFrame.frames.find(frame => frame.url === 'about:srcdoc');
    if (!board) throw new Error('The artboard did not load.');
    await board.executeJavaScript(`(async () => {
      if (document.readyState !== 'complete') {
        await new Promise(resolve => addEventListener('load', resolve, {once: true}));
      }
      await document.fonts.ready;
      await Promise.all(Array.from(document.images, image => image.decode().catch(() => {})));
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      return true;
    })()`);
    // Renderer animation frames precede compositor submission. Invalidate the
    // offscreen surface and wait for a composited frame before taking a copy.
    await new Promise(resolve => {
      contents.once('paint', resolve);
      contents.invalidate();
    });
    const { data } = await debuggerAPI.sendCommand('Page.captureScreenshot', {
      format: format === 'jpeg' ? 'jpeg' : 'png', ...(format === 'jpeg' ? { quality: 92 } : {}),
      clip: { x: 0, y: 0, width, height, scale: 1 }, captureBeyondViewport: true,
    });
    snapshot = Buffer.from(data, 'base64');
    if (format !== 'pdf') return snapshot;
    // Chromium paginates a sandboxed iframe during printing. Print the same
    // composed pixels as PNG so canvas content, fixed elements and media rules
    // keep their screen appearance across the whole single-page PDF.
    await win.loadURL(printURL);
    await contents.executeJavaScript('document.images[0].decode()');
    return contents.printToPDF({
      printBackground: true, pageSize: { width: width / 96, height: height / 96 },
      margins: { top: 0, right: 0, bottom: 0, left: 0 }, pageRanges: '1',
    });
  }
  try {
    return await Promise.race([
      render(),
      new Promise((_resolve, reject) => job.arm(30_000, () => reject(new Error('Rendering the artboard timed out.')))),
    ]);
  } finally {
    job.abort();
    if (!win.isDestroyed()) win.destroy();
    ses.removeListener('will-download', block);
    ses.protocol.unhandle('https');
    ses.webRequest.onBeforeRequest(null);
  }
}
