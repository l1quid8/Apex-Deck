const { app, nativeImage } = require('electron');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const http = require('node:http');
const { inflateSync } = require('node:zlib');
const { pathToFileURL } = require('node:url');

app.on('window-all-closed', () => {});
app.whenReady().then(async () => {
  const { renderDesignExport } = await import(pathToFileURL(path.resolve(__dirname, '../../desktop/designExport.mjs')));
  let hits = 0;
  const server = http.createServer((_req, res) => { hits++; res.end(); });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  try {
    const width = 2304, height = 1680;
    const staticSource = '<style>html,body{margin:0;background:#f00}b{position:fixed;right:0;bottom:0;width:80px;height:80px;background:#00f}</style><b></b>';
    const scriptedSource = staticSource + '<img src="http://127.0.0.1:' + server.address().port + '/asset">' +
      '<script>if(innerWidth===' + width + '&&innerHeight===' + height + '&&typeof require==="undefined"&&window.origin==="null"){document.body.style.background="#0f0";document.documentElement.style.background="#0f0"}</script>';
    // Electron may decode tagged monitor-profile colors into their native gamut.
    function primary(sample, channel) {
      assert.ok(sample[channel] >= 190 && sample.every((v, i) => i === channel || v < sample[channel] - 90),
        'Expected color channel ' + channel + ' to dominate ' + sample);
    }
    await Promise.all([['png', staticSource], ['jpeg', scriptedSource], ['pdf', scriptedSource]].map(async ([format, source]) => {
      const bytes = await renderDesignExport(source, format, width, height);
      if (process.env.APEX_DESIGN_EXPORT_EVIDENCE) fs.writeFileSync(path.join(process.env.APEX_DESIGN_EXPORT_EVIDENCE, 'board.' + format), bytes);
      if (format === 'pdf') {
        const pdf = bytes.toString('latin1');
        const box = pdf.match(/\/MediaBox\s*\[\s*0\s+0\s+([\d.]+)\s+([\d.]+)\s*\]/);
        assert.ok(box, 'PDF has a media box');
        assert.ok(Math.abs(Number(box[1]) - width * 72 / 96) < 1);
        assert.ok(Math.abs(Number(box[2]) - height * 72 / 96) < 1);
        assert.equal((pdf.match(/\/Type\s*\/Page\b/g) || []).length, 1);
        // The page contains a lossless RGB snapshot of the composed screen pixels.
        const stream = pdf.match(/\/Subtype \/Image\s+\/Width (\d+)\s+\/Height (\d+)[^]*?\/FlateDecode[^]*?stream\r?\n([^]*?)\r?\nendstream/);
        assert.ok(stream, 'PDF contains the rendered board');
        assert.deepEqual([Number(stream[1]), Number(stream[2])], [width, height]);
        const pixels = inflateSync(Buffer.from(stream[3], 'latin1'));
        const rgb = (x, y) => Array.from(pixels.subarray(3 * (width * y + x), 3 * (width * y + x) + 3));
        primary(rgb(100, 100), 1);
        primary(rgb(width - 10, height - 10), 2);
      } else {
        const image = nativeImage.createFromBuffer(bytes);
        assert.deepEqual(image.getSize(), { width, height });
        const sample = (x, y) => [...image.crop({ x, y, width: 1, height: 1 }).toBitmap()].slice(0, 3);
        // BGRA pixels: static red vs scripted green, plus the bottom-right blue marker.
        primary(sample(100, 100), format === 'png' ? 2 : 1);
        primary(sample(width - 10, height - 10), 0);
      }
    }));
    assert.equal(hits, 0);
    await assert.rejects(renderDesignExport('', 'png', 8000, 8000), /size limit/);
    console.log('Verified static PNG and sandboxed script JPEG pixels at 2304×1680, one 1728×1260 pt PDF page, and zero external requests.');
    app.exit(0);
  } finally { server.close(); }
}).catch(error => { console.error(error); app.exit(1); });
