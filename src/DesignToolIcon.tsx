const paths: Record<string, string> = {
  select: "M5 3l13 10-7 1-3.5 6z",
  hand: "M7 11V6a1.4 1.4 0 0 1 2.8 0v5-7a1.4 1.4 0 0 1 2.8 0v7-6a1.4 1.4 0 0 1 2.8 0v6-4a1.4 1.4 0 0 1 2.8 0v7c0 4-2 7-6 7-2.5 0-4-1.2-5.3-3.2l-3.5-5.3a1.4 1.4 0 0 1 2.1-1.8L7 12",
  text: "M4 5h16M12 5v15M8 20h8",
  artboard: "M5 2v18h17M2 5h17v17",
  note: "M4 4h16v10l-6 6H4zM14 20v-6h6",
  pencil: "m5 15-1 5 5-1L20 8l-4-4zM13 7l4 4",
  rectangle: "M4 5h16v14H4z",
  oval: "M21 12a9 7 0 1 1-18 0 9 7 0 0 1 18 0z",
  line: "m4 20 16-16",
  arrow: "m4 20 15-15M11 5h8v8",
  comment: "M4 4h16v12H10l-6 5zM8 9h8",
};
export function DesignToolIcon({ tool }: { tool: string }) {
  return (
    <svg
      width="17"
      height="17"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={paths[tool]} />
    </svg>
  );
}
