import { useLayoutEffect, useRef, useState } from "react";
import { reviewChecks } from "../AssistantReview";
import type { AssistantRef } from "../assistantIdentity";
import type { LinkedJob, SharedProject } from "../alfred/projectLinks";
import type { PersonalAssistantRecord } from "../personalAssistant";
import { projectReviewTarget, readProjectReview, type ProjectReviewInput, type ReviewData, type ReviewTarget } from "./projectReview.ts";

type Inputs = Pick<ProjectReviewInput, "rows" | "registry" | "hosts"> & {record?: PersonalAssistantRecord | null; active: boolean};
type Exchange = {revision: string; request: string; reply: string; key: string; host: ReviewTarget["host"]; grantId: string; jobId: string; message: number};

export function changesReply(project: string, data: ReviewData): string {
  const outcomes = reviewChecks(data.checks).map(entry => (entry.passed ? "Passed" : "Failed") + " · " + entry.command);
  const diff = data.diff ? "Here’s what changed in " + project + ". You can apply it on the project computer.\n\n" + data.diff
    : "I couldn’t find a recorded diff for " + project + ".";
  return [diff, ...outcomes].join("\n");
}

function currentTarget(input: Inputs, match: Pick<Exchange, "grantId" | "jobId" | "message">) {
  const {record} = input;
  const book = record?.remoteProjects;
  const grant = book?.grants.find(item => item.id === match.grantId);
  const job = book?.jobs.find(item => item.id === match.jobId);
  if (!input.active || !record || !grant || !job || record.counters?.message !== match.message) return;
  const assistant = {hostId:record.hostId, assistantId:record.id};
  const target = projectReviewTarget({...input, assistant, grant, job});
  return typeof target === "string" ? undefined : target;
}

export function usePhoneProjectChanges(input: Inputs) {
  const [exchange, setExchange] = useState<Exchange>();
  const ticket = useRef(0);
  const current = useRef(input);
  useLayoutEffect(() => { current.current = input; });
  const target = exchange && currentTarget(input, exchange);
  const visible = exchange && target?.host === exchange.host && target.key === exchange.key ? exchange : undefined;
  const clear = () => { ticket.current++; setExchange(undefined); };
  useLayoutEffect(() => {
    if (exchange && !visible) clear();
  }, [exchange, visible]);
  useLayoutEffect(() => {
    if (!input.active) { clear(); return; }
    document.addEventListener("visibilitychange", clear);
    return () => { ticket.current++; document.removeEventListener("visibilitychange", clear); };
  }, [input.active]);
  useLayoutEffect(() => {
    if (!visible) return;
    const {host} = visible;
    const status = host.connection.get().status;
    return host.connection.subscribe(() => {
      if (status !== host.connection.get().status || host.tier !== "full") clear();
    });
  }, [visible]);

  const show = async (assistant: AssistantRef, grant: SharedProject, job: LinkedJob, request: string) => {
    const record = input.record;
    if (!input.active || !record?.counters || record.id !== assistant.assistantId || record.hostId !== assistant.hostId || document.hidden)
      throw new Error("Open the original conversation to see these changes.");
    const target = projectReviewTarget({...input, assistant, grant, job});
    if (typeof target === "string") throw new Error(target);
    const {host, key} = target;
    const match = {grantId:grant.id, jobId:job.id, message:record.counters.message};
    const attempt = ++ticket.current;
    const valid = () => {
      if (attempt !== ticket.current || document.hidden) return false;
      const currentView = currentTarget(current.current, match);
      return currentView?.key === key && currentView.host === host;
    };
    const data = await readProjectReview(target, valid);
    if (!valid()) throw new Error("The project changed before I could show it. Ask again to see the latest changes.");
    setExchange({...match, revision:"project:" + attempt, key, host, request, reply:changesReply(grant.project, data)});
  };
  return {show, clear, exchange:visible};
}
