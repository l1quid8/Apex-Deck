/** Whether Full-access agents are told to open pull requests themselves. Defaults to off. */
export function agentsOpenPullRequests(raw: unknown): boolean {
  return (raw as { agentsOpenPullRequests?: unknown } | null)?.agentsOpenPullRequests === true;
}
