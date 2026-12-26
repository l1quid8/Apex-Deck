import type { AlfredAsk, AssistantCapability, CapabilityGrant, PermissionScope, PersonalAssistantRecord } from "../personalAssistant.ts";

export const neverAsk = (record: PersonalAssistantRecord): CapabilityGrant[] => (record.permissions?.grants ?? []).filter(grant => grant.mode === "always" && !grant.revoked);

/** Each saved "Always allow": its plain name, and the Always ask entries that override it. */
const PLAIN: Record<AssistantCapability, [label: string, ...asks: AlfredAsk[]]> = {
  conversationRead: ["Reading conversations"], statusRead: ["Checking status"], fileRead: ["Reading files", "reading"],
  threadCreate: ["Creating threads", "work"], threadOrganize: ["Renaming and sorting threads", "tidy"], threadArchive: ["Archiving threads", "tidy"],
  threadTrash: ["Moving threads to Trash", "tidy"], threadDelete: ["Deleting threads for good", "delete"],
  participantAdd: ["Adding agents to threads", "work"], participantRemove: ["Removing agents from threads", "work"],
  agentAssign: ["Assigning agents", "work"], agentMessage: ["Messaging agents", "work"], workPause: ["Pausing work", "work"], workResume: ["Resuming work", "work"],
  fileEdit: ["Editing files", "files"], commandRun: ["Running commands and tests", "commands"], browserUse: ["Using the browser", "browser", "send"],
  computerUse: ["Using apps on your Mac", "apps", "browser", "send", "delete"], spend: ["Model replies, helpers and summaries"], publish: ["Publishing", "send"], approvalDelegate: ["Approving other agents' requests", "approve"],
};
export const allowedLabel = (grant: CapabilityGrant) => PLAIN[grant.capability]?.[0] ?? "Another action";
export function overriddenBy(grant: CapabilityGrant, alwaysAsk: AlfredAsk[]): boolean {
  const [, ...asks] = PLAIN[grant.capability] ?? ["Another action"];
  return asks.some(ask => alwaysAsk.includes(ask));
}

const folder = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;
export function whereLabel(scope: PermissionScope, threads: Record<string, string> = {}): string {
  if (scope.kind === "allProjects") return "Every project";
  if (scope.kind === "project") return `In ${folder(scope.cwd)}`;
  return `${threads[scope.thread] ? `Thread “${threads[scope.thread]}”` : "One thread"} in ${folder(scope.cwd)}`;
}
