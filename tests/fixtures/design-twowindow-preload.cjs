const { contextBridge, ipcRenderer } = require('electron');
contextBridge.exposeInMainWorld('__popout', {
  send: (action) => ipcRenderer.send('popout-action', action),
  onAction: (cb) => { const f = (_e, a) => cb(a); ipcRenderer.on('popout-action', f); return () => ipcRenderer.off('popout-action', f); },
  close: () => ipcRenderer.send('popout-close'),
});
