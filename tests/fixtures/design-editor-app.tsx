import { createRoot } from "react-dom/client";
import { useState } from "react";
import { DesignPanel } from "../../src/DesignPanel";
import { captureDesignContext } from "../../src/designContext";
import { sourceHash } from "../../src/designWorkspace";
import "../../src/styles.css";

const manifest = "design/Draft/canvas.json";
const artboard = "design/Draft/Home.dc.html";
const disks: Record<string, Record<string, string>> = {};
for (const host of ["alpha", "beta"])
  disks[host] = {
    [manifest]: JSON.stringify({
      version: 1,
      pages: [{ id: "home", name: "Home" }],
      artboards: [
        {
          id: "home",
          page: "home",
          file: "Home.dc.html",
          w: 390,
          h: 640,
          is_interactive: true,
        },
      ],
    }),
    [artboard]:
      "<!doctype html><body><p>" +
      host +
      " original</p><button onclick=\"this.textContent='Pressed'\">Press</button></body>",
  };
let interruptManifest = false;
const routes = Object.fromEntries(
  Object.keys(disks).map((host) => [
    host,
    {
      workspaceRead: async (file: string) => disks[host][file] ?? null,
      designSave: async (
        file: string,
        _cwd: string,
        expected: string | null,
        value: string,
      ) => {
        if (interruptManifest && file === manifest)
          throw new Error("Test interruption");
        const before = disks[host][file];
        if (
          (before === undefined ? null : await sourceHash(before)) !== expected
        )
          throw new Error("changed-on-disk");
        disks[host][file] = value;
        return sourceHash(value);
      },
    },
  ]),
);
function Fixture() {
  const [pinned, setPin] = useState("alpha");
  const [room, setRoom] = useState("alpha");
  const [open, setOpen] = useState(true);
  Object.assign(window, {
    fixture: {
      disks,
      artboard,
      manifest,
      context: () => captureDesignContext(pinned, pinned),
      switchRoom: setRoom,
      openDesign: setPin,
      setOpen,
      interrupt: (on: boolean) => (interruptManifest = on),
      changeDisk: (source: string) => (disks.alpha[artboard] = source),
    },
  });
  return (
    <div
      style={{
        height: "100vh",
        width: Number(new URLSearchParams(location.search).get("width")) || 460,
      }}
    >
      {open && (
        <DesignPanel
          host={pinned}
          pinned={pinned !== room}
          designPath={manifest}
          cwd={"/" + pinned}
          backend={routes[pinned]}
        />
      )}
    </div>
  );
}
createRoot(document.getElementById("root")!).render(<Fixture />);
