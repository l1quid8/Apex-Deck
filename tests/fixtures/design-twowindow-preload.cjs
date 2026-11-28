const { contextBridge, ipcRenderer } = require("electron");
contextBridge.exposeInMainWorld("__popout", {
  send: (action) => ipcRenderer.send("popout-action", action),
  onAction: (cb) => ipcRenderer.on("popout-action", (_e, action) => cb("", action)),
  close: (role) => ipcRenderer.send("popout-close", role),
  spawn: (role) => ipcRenderer.invoke("popout-spawn", role),
});
