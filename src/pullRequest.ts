// The pull request a thread last sent, as its machine reports it on `chat_list`.

/** GitHub's four states. A draft is an open pull request marked as one. */
export type PullState = "open" | "draft" | "merged" | "closed";
export interface ThreadPull {
  /** `owner/name` on github.com. */
  repo: string;
  number: number;
  /** Absent until GitHub has answered that machine. */
  state?: PullState;
}

const STATES: readonly unknown[] = ["open", "draft", "merged", "closed"] satisfies PullState[];
/** The host's own rule for a repository name, so a link can only lead to a GitHub pull request. */
const REPO = /^(?!-|\.{1,2}\/)[\w.-]+\/(?!-|\.{1,2}$)[\w.-]+$/;

export function readPull(raw: unknown): ThreadPull | undefined {
  if (raw === null || typeof raw !== "object") return undefined;
  const { repo, number, state } = raw as Record<string, unknown>;
  if (typeof repo !== "string" || !REPO.test(repo) || !Number.isSafeInteger(number) || (number as number) < 1) return undefined;
  return { repo, number: number as number, ...(STATES.includes(state) ? { state: state as PullState } : {}) };
}

export const samePull = (a?: ThreadPull, b?: ThreadPull) => a?.repo === b?.repo && a?.number === b?.number && a?.state === b?.state;

export const pullUrl = (pull: ThreadPull) => `https://github.com/${pull.repo}/pull/${pull.number}`;

/** The colour in words, for tooltips and screen readers. */
export const pullWords = (pull: ThreadPull) => `Pull request #${pull.number}${pull.state ? `, ${pull.state}` : ""}`;
