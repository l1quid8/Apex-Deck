import { frameDocument } from "./artifactFrame.ts";

export type LayerBox = { x: number; y: number; width: number; height: number };
export type LayerPoint = { x: number; y: number };
export const layerTools = ["text", "note", "pencil", "rectangle", "oval", "line", "arrow", "comment"];
const SVG_NS = "http://www.w3.org/2000/svg";

export function readLayerDocument(source: string) {
  // A detached document with no browsing context keeps parsing inert. Scripts
  // and resource-bearing elements are never mounted in Deck's own document.
  const doc = document.implementation.createHTMLDocument("");
  doc.open();
  doc.write(source);
  doc.close();
  return doc;
}

export function layerNodes(doc: Document) {
  return Array.from(doc.body.querySelectorAll<HTMLElement | SVGElement>("*")).filter(
    (el) => !el.closest("script,style,link,meta,title,template,noscript,defs,head"),
  );
}

export function serializeLayers(doc: Document, source: string) {
  if (/^\s*(?:<\?xml[^>]*>\s*)?<svg\b/i.test(source) && doc.body.firstElementChild)
    return (
      (source.match(/^\s*(<\?xml[^>]*>\s*)/)?.[1] || "") +
      new XMLSerializer().serializeToString(doc.body.firstElementChild)
    );
  const serializer = new XMLSerializer();
  return Array.from(doc.childNodes, (node) =>
    node === doc.documentElement ? doc.documentElement.outerHTML : serializer.serializeToString(node),
  ).join("\n");
}

export function layerLabel(el: Element) {
  return (
    el.getAttribute("data-layer-name") ||
    el.getAttribute("aria-label") ||
    el.id ||
    (el.textContent || "").trim().slice(0, 40) ||
    el.localName
  );
}

export function layerSelector(el: Element): string {
  if (el.id && el.ownerDocument.querySelectorAll("#" + CSS.escape(el.id)).length === 1)
    return "#" + CSS.escape(el.id);
  const parts: string[] = [];
  for (let node: Element | null = el; node && node.localName !== "body"; node = node.parentElement) {
    const siblings: Element[] = node.parentElement ? Array.from(node.parentElement.children) : [];
    parts.unshift(CSS.escape(node.localName) + ":nth-child(" + (siblings.indexOf(node) + 1) + ")");
  }
  return ["body", ...parts].join(" > ");
}

/** Clone a layer without duplicate IDs. Keep fragment links, label/ARIA
 * relationships and SVG paint servers pointing at their cloned targets. */
export function copyLayer(target: Document, original: Element) {
  const copy = target.importNode(original, true) as HTMLElement | SVGElement;
  const elements = [copy, ...copy.querySelectorAll("*")];
  const replacements = new Map<string, string>();
  for (const element of elements) {
    if (!element.id || !target.getElementById(element.id)) continue;
    const old = element.id;
    element.id = old + "-" + crypto.randomUUID().slice(0, 8);
    replacements.set(old, element.id);
  }
  const idLists = new Set([
    "for",
    "headers",
    "aria-labelledby",
    "aria-describedby",
    "aria-controls",
    "aria-owns",
    "aria-activedescendant",
  ]);
  for (const element of elements)
    for (const attr of element.attributes) {
      if (idLists.has(attr.name))
        attr.value = attr.value
          .split(/\s+/)
          .map((id) => replacements.get(id) || id)
          .join(" ");
      else if ((attr.name === "href" || attr.name === "xlink:href") && attr.value.startsWith("#"))
        attr.value = "#" + (replacements.get(attr.value.slice(1)) || attr.value.slice(1));
      else if (attr.value.includes("url("))
        attr.value = attr.value.replace(/url\(#([^)]+)\)/g, (full, id: string) =>
          replacements.has(id) ? "url(#" + replacements.get(id) + ")" : full,
        );
    }
  return copy;
}

export function drawingBounds(points: LayerPoint[]): LayerBox {
  const xs = points.map((p) => p.x);
  const ys = points.map((p) => p.y);
  const x = Math.min(...xs),
    y = Math.min(...ys);
  return { x, y, width: Math.max(...xs) - x, height: Math.max(...ys) - y };
}

export function insertLayer(
  doc: Document,
  tool: string,
  points: LayerPoint[],
  value = "",
  anchor?: Element,
  anchorPosition = "static",
) {
  const bounds = drawingBounds(points);
  const stroke = ["pencil", "line", "arrow"].includes(tool);
  const el = stroke ? doc.createElementNS(SVG_NS, "svg") : doc.createElement("div");
  el.setAttribute("data-layer-name", tool.charAt(0).toUpperCase() + tool.slice(1));
  const style = el.style;
  style.position = "absolute";
  style.left = bounds.x + "px";
  style.top = bounds.y + "px";
  style.boxSizing = "border-box";
  if (stroke) {
    const w = Math.max(1, bounds.width),
      h = Math.max(1, bounds.height);
    el.setAttribute("width", String(w));
    el.setAttribute("height", String(h));
    el.setAttribute("viewBox", `0 0 ${w} ${h}`);
    style.overflow = "visible";
    const path = doc.createElementNS(SVG_NS, "polyline");
    const line = tool === "pencil" ? points : [points[0], points[points.length - 1]];
    path.setAttribute("points", line.map((p) => `${p.x - bounds.x},${p.y - bounds.y}`).join(" "));
    path.setAttribute("fill", "none");
    path.setAttribute("stroke", "#635bdb");
    path.setAttribute("stroke-width", "3");
    path.setAttribute("stroke-linecap", "round");
    path.setAttribute("stroke-linejoin", "round");
    el.append(path);
    if (tool === "arrow") {
      const [start, end] = line;
      const angle = Math.atan2(end.y - start.y, end.x - start.x);
      const tip = path.cloneNode() as SVGElement;
      const wing = (offset: number) =>
        `${end.x - bounds.x - 10 * Math.cos(angle + offset)},${end.y - bounds.y - 10 * Math.sin(angle + offset)}`;
      tip.setAttribute("points", `${wing(-0.5)} ${end.x - bounds.x},${end.y - bounds.y} ${wing(0.5)}`);
      el.append(tip);
    }
  } else if (tool === "rectangle" || tool === "oval") {
    Object.assign(style, {
      width: (bounds.width || 100) + "px",
      height: (bounds.height || 72) + "px",
      backgroundColor: "#928beb",
      borderRadius: tool === "oval" ? "50%" : "0",
    });
  } else {
    el.textContent = value || (tool === "text" ? "Text" : tool === "note" ? "Note" : "Comment");
    Object.assign(
      style,
      tool === "text"
        ? { color: "#21212a", font: "20px sans-serif" }
        : {
            color: "#442e13",
            backgroundColor: tool === "note" ? "#ffeda6" : "#fce2b4",
            padding: "8px 12px",
            borderRadius: "6px",
            whiteSpace: "pre-wrap",
            font: "14px sans-serif",
          },
    );
  }
  const svg = doc.body.firstElementChild;
  if (svg?.namespaceURI === SVG_NS && svg.localName === "svg" && doc.body.childElementCount === 1) {
    if (stroke) {
      el.setAttribute("x", String(bounds.x));
      el.setAttribute("y", String(bounds.y));
      svg.append(el);
      return el;
    }
    const container = doc.createElementNS(SVG_NS, "foreignObject");
    container.setAttribute("x", String(bounds.x));
    container.setAttribute("y", String(bounds.y));
    container.setAttribute(
      "width",
      String(bounds.width || (tool === "rectangle" || tool === "oval" ? 100 : 180)),
    );
    container.setAttribute("height", String(bounds.height || 72));
    style.position = "relative";
    style.left = "0";
    style.top = "0";
    container.append(el);
    svg.append(container);
    return el;
  }
  if (
    tool === "comment" &&
    anchor &&
    anchor.namespaceURI !== SVG_NS &&
    !anchor.matches(
      "area,base,br,col,embed,hr,img,input,link,meta,param,source,track,wbr,textarea,select,option",
    )
  ) {
    const parent = anchor as HTMLElement;
    if (anchorPosition === "static") parent.style.position = "relative";
    parent.append(el);
  } else doc.body.append(el);
  return el;
}

// This function is stringified into the sandboxed author document. Keep its
// dependencies local. The editor uses its reports only for hit tests and UI.
function observeLayers() {
  let selected = "";
  const report = (type: string, info: object) => parent.postMessage({ designLayer: 1, type, ...info }, "*");
  function locate(id: string) {
    return /^\d+$/.test(id) ? document.querySelector('[data-apex-preview-id="' + id + '"]') : null;
  }
  function measure(el: Element | null) {
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const css = getComputedStyle(el);
    report("geometry", {
      id: selected,
      box: { x: rect.x, y: rect.y, width: rect.width, height: rect.height },
      css: Object.fromEntries(
        [
          "color",
          "background-color",
          "font-size",
          "font-family",
          "font-weight",
          "border-radius",
          "opacity",
          "padding",
          "border",
          "border-color",
          "fill",
          "stroke",
          "box-shadow",
          "display",
          "gap",
          "letter-spacing",
          "line-height",
          "position",
          "left",
          "top",
          "translate",
          "box-sizing",
          "padding-left",
          "padding-right",
          "padding-top",
          "padding-bottom",
          "border-left-width",
          "border-right-width",
          "border-top-width",
          "border-bottom-width",
        ].map((k) => [k, css.getPropertyValue(k)]),
      ),
    });
  }
  function hit(e: MouseEvent) {
    if (!e.isTrusted || !(e.target instanceof Element)) return;
    const el = e.target.closest("[data-apex-preview-id]");
    if (!el) return;
    selected = el.getAttribute("data-apex-preview-id") || "";
    report(e.type === "dblclick" ? "edit" : "select", {
      id: selected,
      extend: e.shiftKey || e.metaKey || e.ctrlKey,
      interactive: !!el.closest("input,textarea,button,select,label,a,[contenteditable],[role=button]"),
    });
    measure(el);
  }
  document.addEventListener("pointerdown", hit, true);
  document.addEventListener("dblclick", hit, true);
  document.addEventListener(
    "click",
    (e) => {
      if (!e.isTrusted || !(e.target instanceof Element)) return;
      const link = e.target.closest("a[href],[data-navigate]");
      const file = link?.getAttribute("data-navigate") ?? link?.getAttribute("href") ?? "";
      if (/\.html?$/i.test(file) && !/^\/|[\\:?#]/.test(file)) {
        e.preventDefault();
        report("navigate", { file });
      }
    },
    true,
  );
  window.addEventListener("message", (e) => {
    if (e.source !== parent || e.data?.designMeasure !== 1 || typeof e.data.id !== "string") return;
    if (Array.isArray(e.data.ids)) {
      const values = e.data.ids.slice(0, 500).flatMap((id: string) => {
        const el = locate(id);
        if (!el) return [];
        const { x, y, width, height } = el.getBoundingClientRect();
        return [{ id, box: { x, y, width, height }, translate: getComputedStyle(el).translate }];
      });
      report("multiple", { values });
    } else if (e.data.hit) {
      let el = document.elementFromPoint(e.data.x, e.data.y)?.closest("[data-apex-preview-id]");
      if (
        el?.matches(
          "area,base,br,col,embed,hr,img,input,link,meta,param,source,track,wbr,textarea,select,option,button,a",
        )
      )
        el = el.parentElement?.closest("[data-apex-preview-id]");
      const rect = el?.getBoundingClientRect();
      if (el && rect && el.namespaceURI !== "http://www.w3.org/2000/svg")
        report("anchor", {
          id: el.getAttribute("data-apex-preview-id"),
          x: rect.x + el.clientLeft - el.scrollLeft,
          y: rect.y + el.clientTop - el.scrollTop,
          request: e.data.hit,
          position: getComputedStyle(el).position,
        });
    } else {
      selected = e.data.id;
      measure(locate(selected));
    }
  });
  // Pinch (Chromium reports it as ctrl+wheel) and ⌘/Ctrl+scroll zoom the
  // editor canvas. Wheel events stay inside this frame, so forward them.
  window.addEventListener(
    "wheel",
    (e) => {
      if (!e.isTrusted || !(e.ctrlKey || e.metaKey)) return;
      e.preventDefault();
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? 400 : 1;
      report("zoom", { x: e.clientX, y: e.clientY, delta: e.deltaY * unit });
    },
    { capture: true, passive: false },
  );
  window.addEventListener("resize", () => measure(locate(selected)));
  document.addEventListener("scroll", () => measure(locate(selected)), true);
  window.addEventListener("load", () => report("ready", {}));
}

export function layerFrame(source: string, generation: string) {
  const doc = readLayerDocument(source);
  layerNodes(doc).forEach((el, i) => el.setAttribute("data-apex-preview-id", String(i)));
  const bridge = doc.createElement("script");
  bridge.textContent = "(" + observeLayers.toString() + ")()";
  doc.head.prepend(bridge);
  const framed = frameDocument("html", doc.documentElement.outerHTML);
  // Only this trusted outer frame can address the parent editor as event.source.
  // Author data may identify a layer; it never carries executable edit commands.
  // A zoom gesture gets its own payload: finite coordinates and delta, nothing else.
  const relay = `<script>addEventListener('message',e=>{const inner=document.querySelector('iframe').contentWindow;if(e.source===inner&&e.data?.designLayer===1&&e.data.type==="zoom"){const {x,y,delta}=e.data;if([x,y,delta].every(Number.isFinite))parent.postMessage({designLayer:1,type:"zoom",x,y,delta,generation:${JSON.stringify(generation)}},'*')}else if(e.source===inner&&e.data?.designLayer===1&&["ready","geometry","select","edit","navigate","anchor","multiple"].includes(e.data.type)){const {type,id,box,css,interactive,extend,file,request,x,y,position,values}=e.data;parent.postMessage({designLayer:1,type,id,box,css,interactive,extend,file,request,x,y,position,values,generation:${JSON.stringify(generation)}},'*')}else if(e.source===parent&&e.data?.designMeasure===1){inner.postMessage({designMeasure:1,id:e.data.id,hit:e.data.hit,x:e.data.x,y:e.data.y,ids:e.data.ids},'*')}})</script>`;
  return framed.replace("</body></html>", relay + "</body></html>");
}
