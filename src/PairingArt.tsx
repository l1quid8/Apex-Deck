import { useId, type CSSProperties } from "react";

import "./pairing-art.css";

export type PairingArtMachine = "mac" | "pc";
export type PairingArtPhase = "number" | "confirm" | "unavailable" | "dialing" | "pair" | "approving" | "paired";

const face = [1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 1, 0, 1, 1, 0, 1, 1, 1, 0];

export function PairingArt({ machine, phase, caption }: { machine: PairingArtMachine; phase: PairingArtPhase; caption: "Connect" | "Device check" }) {
  const id = `pairing-${useId().replace(/[^a-zA-Z0-9_-]/g, "")}`;
  const pc = machine === "pc";
  const complete = phase === "paired";
  const towardComputer = phase === "dialing" || phase === "pair" || phase === "confirm";
  const signal = complete ? "#64e3c0" : "#a997fa";
  return <div className="pairing-art" data-machine={machine} data-phase={phase}>
    <div className="pairing-art-brand">
      <img className="pairing-art-mark" src="/branding/mark.svg" alt="" />
      <strong>Apex Deck</strong><span className="pairing-art-divider" aria-hidden="true" />
      <span>{caption}</span>
    </div>
    <svg className="pairing-art-devices" aria-hidden="true" viewBox="0 0 252 108" fill="none">
      <defs>
        <linearGradient id={`${id}-metal`} x2=".28" y2="1"><stop stopColor="#e1e7ef"/><stop offset=".43" stopColor="#858c9c"/><stop offset=".78" stopColor="#454e5d"/><stop offset="1" stopColor="#88909e"/></linearGradient>
        <linearGradient id={`${id}-base`} x2="0" y2="1"><stop stopColor="#d3d9df"/><stop offset=".48" stopColor="#acb5c2"/><stop offset="1" stopColor="#59616f"/></linearGradient>
        <radialGradient id={`${id}-display`} cy="1" r="1.05"><stop stopColor="#257766"/><stop offset=".53" stopColor="#163b3c"/><stop offset="1" stopColor="#111820"/></radialGradient>
        <radialGradient id={`${id}-mobile`} cy="0" r="1.05"><stop stopColor="#453c6d"/><stop offset="1" stopColor="#1c1b30"/></radialGradient>
      </defs>
      <g strokeLinejoin="round" strokeLinecap="round">
        <rect x="14" y="10" width="120" height="80" rx="7.6" fill="#080b12" stroke={`url(#${id}-metal)`} strokeWidth="2"/>
        <rect x="18" y="14" width="112" height="72" rx="4.4" fill={`url(#${id}-display)`}/>
        {!pc && <><path d="M63 14h22v2a2 2 0 0 1-2 2H65a2 2 0 0 1-2-2Z" fill="#080b12"/><circle cx="74" cy="15.3" r="1" fill="#404959"/></>}
        <image href="/branding/mark.svg" x="47" y="24" width="54" height="54"/>
        {pc
          ? <path d="M66 90h16l2 9h10v3H54v-3h10Z" fill={`url(#${id}-base)`}/>
          : <><path d="M3 89h142v2q-3 6-13 6H16Q6 97 3 91Z" fill={`url(#${id}-base)`}/><path d="M60 89h28l-2 2H62Z" fill="#7b8493"/></>}
        <path d="M208 33v11m0 5v11m40-20v16" stroke="#8c98a5" strokeWidth="2.5"/>
        <rect x="208" y="9" width="40" height="88" rx="10" fill="#070812" stroke={`url(#${id}-metal)`} strokeWidth="2"/>
        <rect x="211" y="12" width="34" height="82" rx="7" fill={`url(#${id}-mobile)`}/>
        <rect x="221" y="14" width="14" height="4" rx="2" fill="#070810"/>
        <g transform="translate(216.5 40.5)" fill="#c1b1ff">
          {face.map((on, i) => <rect key={i} x={(i % 5) * 4.8} y={Math.floor(i / 5) * 4.8} width="3.95" height="3.95" rx=".4" opacity={on ? 1 : .11}/>) }
        </g>
        <path d="M221 91h14" stroke="#eae5ff" strokeWidth="1.35"/>
        <g key={phase}>
          {Array.from({ length: 7 }, (_, i) => <circle key={i} className="pairing-art-signal"
            style={{ "--pairing-step": towardComputer ? 6 - i : i } as CSSProperties}
            cx={144 + i * 9} cy="52" r={i === 3 ? 2.6 : 1.65} fill={i < 3 ? "#55d9b3" : signal}/>)}
          {complete && <g className="pairing-art-check">
            <circle cx="171" cy="52" r="12" fill="#69e3c3"/>
            <path d="m165.5 52 4 4 7-8" stroke="#133e35" strokeWidth="2.25"/>
          </g>}
        </g>
      </g>
    </svg>
  </div>;
}
