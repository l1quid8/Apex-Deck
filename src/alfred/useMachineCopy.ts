import { useLayoutEffect, useRef, useState } from "react";
import type { PersonalLane } from "../personalAssistant.ts";
import { previewCopy } from "../machineFolder.ts";
import { copyIntent, copyTarget } from "./copyChoice.ts";
import { isDecline, isWorkAnswer } from "./chatWork.ts";

type Copy = { scope:string; revision:number; text:string; request:string; reply:string };

export function useMachineCopy(lane: PersonalLane | undefined | null, from: number, active: boolean) {
  const [copy, setCopy] = useState<Copy>();
  const [problem, setProblem] = useState("");
  const sequence = useRef(0);
  const picker = useRef<HTMLInputElement | null>(null);
  const target = active && !lane?.offline && lane?.copyMachineFile && lane.assistant ? copyTarget(lane.assistant, from) : undefined;
  const visible = copy && copy.scope === target?.scope ? copy : undefined;
  const reset = () => {
    sequence.current++;
    picker.current?.remove();
    picker.current = null;
    setCopy(undefined);
    setProblem("");
  };
  useLayoutEffect(() => {
    reset();
    if (!target) return;
    const hide = () => { if (document.hidden && !picker.current) reset(); };
    document.addEventListener("visibilitychange", hide);
    return () => {
      sequence.current++;
      picker.current?.remove();
      picker.current = null;
      document.removeEventListener("visibilitychange", hide);
    };
  }, [target?.scope]);

  const submit = (text:string, plain = true): Promise<void> | undefined => {
    const intent = copyIntent(text);
    if (!intent && !visible) {
      if (target) reset();
      return;
    }
    if (!plain) throw new Error("Send your reply about the copy on its own, without attachments or quotes.");
    if (visible && (isDecline(text) || /^(?:discard|cancel)[.!]?$/i.test(text.trim()))) {
      reset();
      return Promise.resolve();
    }
    if (visible && !intent && isWorkAnswer(text)) throw new Error("Say “use this copy” to share the text, or “discard this copy” to keep it private.");
    if (!intent) { reset(); return; }
    if (intent === "discard") { reset(); return Promise.resolve(); }
    if (!target || !lane?.copyMachineFile || document.hidden)
      throw new Error("I need one file request waiting for your computer. Reconnect and check the latest message.");
    if (intent === "use") {
      if (!visible || visible.revision !== sequence.current) throw new Error("Say “use a copy” to choose and review the file first.");
      reset();
      return lane.copyMachineFile(target.taskId, target.revision, visible.text);
    }
    reset();
    const attempt = sequence.current;
    const input = document.createElement("input");
    input.hidden = true;
    input.type = "file";
    input.accept = ".txt,.md,.csv,.tsv";
    picker.current = input;
    const close = () => {
      if (picker.current === input) picker.current = null;
      input.remove();
    };
    input.oncancel = close;
    input.onchange = async () => {
      const file = input.files?.[0];
      close();
      if (!file || attempt !== sequence.current) return;
      try {
        const body = await previewCopy(file);
        if (attempt !== sequence.current || document.hidden) return;
        const reply = "I can use this text for " + target.label + ". It will go to " + lane.name + " on " + lane.hostName +
          " and may be shared with its model.\n\n" + body + "\n\nSay “use this copy” to send the text above, or “discard this copy” to keep it private.";
        setCopy({scope:target.scope, revision:attempt, text:body, request:text, reply});
      } catch (error) {
        if (attempt === sequence.current) setProblem(error instanceof Error ? error.message : "I couldn’t read that file.");
      }
    };
    document.body.append(input);
    try { input.click(); } catch (error) { close(); throw error; }
    return Promise.resolve();
  };
  return {preview:visible, problem, submit};
}
