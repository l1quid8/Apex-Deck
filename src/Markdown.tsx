import { stripRunnerReport } from "./runner/report.ts";
import { memo, useEffect, useMemo, useState, type ReactNode } from "react";

import { parseBlocks, parseInline, pathLike, sameBlock, type Block, type Inline } from "./markdownText";
import { RichText } from "./RichText";
import { copyText } from "./copyText";

interface Props {
  text: string;
  /** Open a file, folder or web address a link points at. */
  onOpen: (target: string, reveal?: boolean) => void;
  /** Extra controls for a code block's header, beside Copy. `index` is the block's place in the reply. */
  codeAction?: (code: CodeInfo) => ReactNode;
  /** Drawn under a code block, inside its frame, such as the output of running it. */
  codeBelow?: (code: CodeInfo) => ReactNode;
  /** Whether a path in a code span exists; those that do become links. */
  pathExists?: (path: string) => Promise<boolean>;
  /** Draws a fenced block itself, as interactive answers do with apex-ui; undefined keeps the code view. */
  fence?: (code: { language: string; text: string }) => ReactNode | undefined;
}

/**
 * A bot's reply, drawn from the markdown it was written in.
 *
 * Structure (headings, lists, code blocks, tables) comes from markdownText.ts.
 * Links are left to RichText, so they behave the same here as everywhere
 * else in the chat.
 */
export interface CodeInfo { language: string; text: string; index: number }

export function Markdown({ text, onOpen, codeAction, codeBelow, pathExists, fence }: Props) {
  const blocks = useMemo(() => parseBlocks(stripRunnerReport(text)), [text]);
  return (
    <div className="md">
      {blocks.map((block, i) => (
        <BlockView key={i} index={i} block={block} onOpen={onOpen} pathExists={pathExists} codeAction={codeAction} codeBelow={codeBelow} fence={fence} />
      ))}
    </div>
  );
}

const InlineText = memo(function InlineText({ source, onOpen, pathExists }: { source: string; onOpen: Props["onOpen"]; pathExists?: Props["pathExists"] }) {
  const spans = useMemo(() => parseInline(source), [source]);
  const draw = (span: Inline, key: number): ReactNode => {
    switch (span.kind) {
      case "text":
        return <RichText key={key} text={span.text} onOpen={onOpen} />;
      case "code":
        return pathExists && pathLike(span.text) ? <PathCode key={key} path={span.text.trim()} onOpen={onOpen} pathExists={pathExists} /> : <code key={key}>{span.text}</code>;
      case "bold":
        return <strong key={key}>{span.children.map(draw)}</strong>;
      case "italic":
        return <em key={key}>{span.children.map(draw)}</em>;
      case "strike":
        return <s key={key}>{span.children.map(draw)}</s>;
    }
  };
  return <>{spans.map(draw)}</>;
});

/** A path in a code span: a link like any other once it's known to exist, plain code until then. */
function PathCode({ path, onOpen, pathExists }: { path: string; onOpen: Props["onOpen"]; pathExists: NonNullable<Props["pathExists"]> }) {
  const [real, setReal] = useState(false);
  useEffect(() => {
    let alive = true;
    pathExists(path).then((yes) => alive && setReal(yes), () => {});
    return () => { alive = false; };
  }, [path, pathExists]);
  return <code>{real ? <RichText text={`[${path}](${path})`} onOpen={onOpen} /> : path}</code>;
}

interface BlockProps extends Pick<Props, "onOpen" | "pathExists" | "codeAction" | "codeBelow" | "fence"> { block: Block; index: number }

/**
 * A chat redraws with every word an agent writes, and its finished replies with
 * it. A block that reads the same is left alone. Only a code block shows what
 * codeAction, codeBelow and fence return, so only a code block follows them.
 */
const sameView = (a: BlockProps, b: BlockProps) =>
  a.index === b.index && a.onOpen === b.onOpen && a.pathExists === b.pathExists && sameBlock(a.block, b.block) &&
  (a.block.kind !== "code" || (a.codeAction === b.codeAction && a.codeBelow === b.codeBelow && a.fence === b.fence));

const BlockView = memo(function BlockView({ block, index, onOpen, pathExists, codeAction, codeBelow, fence }: BlockProps) {
  const inline = (source: string) => <InlineText source={source} onOpen={onOpen} pathExists={pathExists} />;
  switch (block.kind) {
    case "paragraph":
      return <p>{inline(block.text)}</p>;
    case "heading":
      return (
        <p className={`md-heading level-${Math.min(block.level, 4)}`} role="heading" aria-level={block.level}>
          {inline(block.text)}
        </p>
      );
    case "code": {
      const drawn = fence?.({ language: block.language, text: block.text });
      if (drawn !== undefined) return <>{drawn}</>;
      const code = { language: block.language, text: block.text, index };
      return <CodeBlock language={block.language} text={block.text} action={codeAction?.(code)} below={codeBelow?.(code)} />;
    }
    case "quote":
      return <blockquote>{inline(block.text)}</blockquote>;
    case "rule":
      return <hr />;
    case "list": {
      // Numbered items keep the numbers they were written with, so a list
      // that starts at 3 or is split by a paragraph still reads correctly.
      return (
        <ul className={block.ordered ? "md-list numbered" : "md-list"}>
          {block.items.map((item, i) => (
            <li key={i} style={{ marginLeft: `${item.depth * 1.4}em` }}>
              <span className="md-marker" aria-hidden={item.number === undefined}>
                {item.number !== undefined ? `${item.number}.` : "•"}
              </span>
              <span className="md-item">{inline(item.text)}</span>
            </li>
          ))}
        </ul>
      );
    }
    case "table":
      return (
        <div className="md-table">
          <table>
            <thead>
              <tr>
                {block.header.map((cell, i) => (
                  <th key={i}>{inline(cell)}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {block.rows.map((row, r) => (
                <tr key={r}>
                  {row.map((cell, c) => (
                    <td key={c}>{inline(cell)}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
  }
}, sameView);

function CodeBlock({ language, text, action, below }: { language: string; text: string; action?: ReactNode; below?: ReactNode }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    if (!await copyText(text)) return;
    setCopied(true);
    setTimeout(() => setCopied(false), 1500);
  };
  return (
    <div className="md-code">
      <div className="md-code-head">
        <span>{language || "code"}</span>
        <span className="md-code-actions">
          {action}
          <button type="button" onClick={copy}>
            {copied ? "Copied" : "Copy"}
          </button>
        </span>
      </div>
      <pre>
        <code>{text}</code>
      </pre>
      {below}
    </div>
  );
}
