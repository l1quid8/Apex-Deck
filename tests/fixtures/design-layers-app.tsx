import React, { useState } from "react";
import { createRoot } from "react-dom/client";
import { DesignLayers } from "../../src/DesignLayers";

function App() {
  const [source, change] = useState(
    '<!doctype html><html lang="en"><head><style>body{margin:0}button{height:40px;width:160px}</style></head><body><button onclick="this.innerText=\'Clicked\'">Press</button><section><h2>Heading</h2></section></body></html>',
  );
  const [tool, setTool] = useState("select");
  const [host, setHost] = useState<HTMLElement | null>(null);
  return (
    <>
      <DesignLayers
        source={source}
        width={320}
        height={240}
        zoom={1}
        tool={tool}
        inspectorHost={host}
        onChange={change}
        onSelection={() => {}}
        onNavigate={() => {}}
      />
      <aside ref={setHost}></aside>
      <output hidden id="source">{source}</output>
      {["select", "rectangle", "comment", "play"].map((id) => (
        <button key={id} id={id} onClick={() => setTool(id)}>
          {id}
        </button>
      ))}
    </>
  );
}
createRoot(document.getElementById("root")!).render(<App />);
