import { createContext, useContext } from "react";
import { DEFAULT_REASONING_ICON, type ReasoningIconStyle } from "./reasoningIcons";

export const ReasoningIconContext = createContext<ReasoningIconStyle>(DEFAULT_REASONING_ICON);

const chessPieces = {
  pawn: <path d="M10 10a4 4 0 1 1 4 0c0 3 1 5 4 8H6c3-3 4-5 4-8Z" />,
  rook: <path d="M4 3h3v3h3.5V3h3v3H17V3h3v6l-4 2v4l2 3H6l2-3v-4L4 9ZM8 11h8" />,
  knight: <>
    <path d="M5.5 18V13Q5.5 6 13 4l3.5-2v4l4.5 6-2.5 2.5-5.5-2.5m1.5 1q-.7 3 2.5 5H5.5" />
    <circle cx="15" cy="8.5" r="1.1" fill="currentColor" stroke="none" />
  </>,
  bishop: <>
    <circle cx="12" cy="3" r="1" />
    <path d="M12 4Q3 11 9 15l-3 3h12l-3-3q6-4-3-11ZM9 15h6m-3-4 3-4" />
  </>,
  queen: <path d="m3 6 5 4 4-7 4 7 5-4-4 9 1 3H6l1-3Z M7 15h10" />,
  king: <>
    <path d="M12 2v7m-3-4h6M6 14.5 4 12c-2-5 4-7 8-2 4-5 10-3 8 2l-2 2.5Z" />
    <path d="m6 14.5 1 3.5h10l1-3.5" fill="none" />
  </>,
};

const brain = (
  <g transform="translate(24 0) scale(-1 1)" strokeWidth={1.85}>
    <path d="M5.5 15.1C1 14.8 0 9.2 3.7 7.5Q4 4.3 8.2 4C10 1.9 13.2 1.9 15 3.8Q19.3 3.5 20.2 7.8C23.6 9.8 22.6 15.1 18.6 15.1h-4.2c-2.1 0-2.9 2.2-5.5 2.2q-2.5 0-3.4-2.2Z" />
    <path d="M8.2 4q-1.3 3.2 2 4M15 3.8q-1.3.5-1.5 2.4M20.2 7.8q-2.3-.7-3.4 1.8M14.3 10.3q-3.7-.8-4.3 2.7M5.5 15.1q-1-2.7 1.4-3.9" />
    <path d="m13 15.4 2.8 6M14.5 18.6q5.6 2.4 6-4" />
  </g>
);

// Match the named effort even on providers that skip intermediate levels.
function levelFor(effort: string) {
  switch (effort) {
    case "low": return 1;
    case "adaptive":
    case "medium": return 2;
    case "enabled":
    case "high": return 3;
    case "xhigh": return 4;
    case "max": return 5;
    case "ultra": return 6;
    default: return 0;
  }
}

const pieces = ["pawn", "rook", "knight", "bishop", "queen", "king", "king"] as const;

const networks = [
  { dots: [[3,12],[21,12]], lines: [[0,1]] },
  { dots: [[3,16],[12,5],[21,16]], lines: [[0,1,2]] },
  { dots: [[3,16],[12,5],[21,16]], lines: [[0,1,2,0]] },
  { dots: [[3,12],[10,3.5],[21,12],[14,20.5]], lines: [[0,1,2,3,0]] },
  { dots: [[3,12],[10,3.5],[21,12],[14,20.5]], lines: [[0,1,2,3,0],[0,2]] },
  { dots: [[3,10],[12,3],[21,10],[18,20],[6,20]], lines: [[0,1,2,3,4,0],[0,2],[1,3]] },
  { dots: [[3,10],[12,3],[21,10],[18,20],[6,20],[12,12]], lines: [[0,1,2,3,4,0],[0,5,2],[1,5],[3,5,4]] },
];

function Links({ level }: { level: number }) {
  const { dots, lines } = networks[level];
  return <>
    {lines.map((line, i) => <polyline key={i} strokeWidth={1.65} points={line.map(n => dots[n].join(",")).join(" ")} />)}
    {dots.map(([x, y], i) => <circle key={i} cx={x} cy={y} r={level < 5 ? 2.65 : 2.3} fill="currentColor" stroke="none" />)}
  </>;
}

const branches = [[3,12],[21,12],[20,4],[20,20],[4,4],[4,20],[12,3],[12,21]];

const beats = [
  "M2 12H9L11 10 13 14 15 12H22",
  "M2 12H8L11 8 13 16 16 12H22",
  "M2 12H7L10 6 14 18 17 12H22",
  "M2 12H6L10 3 14 21 18 12H22",
  "M2 12H5L8 6 11 20 15 3 18 12H22",
  "M2 12H4L7 5 10 20 14 3 17 17 20 12H22",
  "M2 12L4 8 7 19 10 3 14 21 17 5 20 16 22 12",
];

export function ReasoningIcon({ effort, style }: { effort: string; style?: ReasoningIconStyle }) {
  const applied = useContext(ReasoningIconContext);
  const icon = style ?? applied;
  const level = levelFor(effort);
  const piece = icon === "chess" ? pieces[level] : undefined;
  const filled = piece && (effort === "ultra" || effort === "minimal");
  return <svg viewBox="0 0 24 24" data-icon={icon} data-piece={piece} data-level={level} aria-hidden="true"
    fill={filled ? "currentColor" : "none"} stroke="currentColor" strokeWidth={1.9} strokeLinecap="round" strokeLinejoin="round">
    {piece && <>
      {chessPieces[piece]}
      <path d="M4 20.5h16" strokeWidth={3.4} />
      {(effort === "none" || effort === "disabled") && <path d="M3 3l18 18" />}
    </>}
    {icon === "brain" && brain}
    {icon === "dot" && <circle cx="12" cy="12" r="8.5" stroke="none" fill="currentColor" />}
    {icon === "linked-dots" && <Links level={level} />}
    {icon === "branches" && <>
      {branches.slice(0, level + 2).map(([x, y], i) => <g key={i}>
        <path d={`M12 12L${x} ${y}`} strokeWidth={1.7} />
        <circle cx={x} cy={y} r={2.1} fill="currentColor" stroke="none" />
      </g>)}
      <circle cx={12} cy={12} r={2.8} fill="currentColor" stroke="none" />
    </>}
    {icon === "pulse" && <>
      <path d={beats[level]} strokeWidth={2} />
      <g fill="currentColor" stroke="none"><circle cx="2.1" cy="12" r="1.9" /><circle cx="21.9" cy="12" r="1.9" /></g>
    </>}
  </svg>;
}
