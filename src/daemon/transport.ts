// Commands and events over apex-daemon's protocol. No Electron and no DOM:
// the desktop bridge and the phone's WebSocket both use this.

import type { Transport } from "../commandBackend.ts";
import { RequestNotSent, type DaemonClient } from "./client.ts";
import { AttachmentAborted, AttachmentDeferred } from "../attachmentRead.ts";

export function toBase64(bytes: Uint8Array): string {
  let text = "";
  for (let at = 0; at < bytes.length; at += 0x8000) text += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
  return btoa(text);
}

export function fromBase64(text: string): Uint8Array {
  const raw = atob(text);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
  return bytes;
}

/** Commands and events over the daemon's protocol; files as base64. */
export function daemonTransport(client: Pick<DaemonClient, "call" | "on"> & Partial<Pick<DaemonClient, "requireCapability" | "hasCapability">>): Transport {
  return {
    supports: capability => client.hasCapability?.(capability) === true,
    call: (...request) => {
      const [cmd] = request;
      const args: Record<string, unknown> | undefined = request[1];
      if (cmd === "personal_transfer" && client.hasCapability?.("alfred_return_preview_v1") !== true)
        throw new RequestNotSent("Update both machines to verify the return copy before stopping Alfred.");
      if ((cmd === "personal_transfer" || cmd === "personal_create") && args?.expectedHostId !== undefined &&
          (!args.expectedHostId || client.hasCapability?.("alfred_paired_setup_v1") !== true ||
           (cmd === "personal_transfer"
              ? !client.hasCapability?.("alfred_owner_transfer_v1") && !client.hasCapability?.("alfred_agent_location_v1")
              : !client.hasCapability?.("assistant_workspace_v4"))))
        throw new RequestNotSent("Update and reconnect to the paired machine before continuing setup.");
      if (cmd === "personal_send_checked" && client.hasCapability?.("alfred_delivery_v1") !== true)
        throw new RequestNotSent("Update the assistant’s machine before retrying queued messages.");
      if (cmd === "personal_reply_cancel" && (args?.expectedHostId !== undefined || args?.expectedRequestId !== undefined) &&
          (!args.expectedHostId || !args.expectedRequestId || client.hasCapability?.("alfred_reply_stop_v1") !== true))
        throw new RequestNotSent("Reconnect to the updated assistant machine with full access to stop this reply.");
      if (cmd === "personal_machine_copy" && client.hasCapability?.("alfred_machine_v2") !== true)
        throw new Error("Update and reconnect to a paired host with full access to attach this copy.");
      if ((cmd === "personal_chat_reply_checked" || (cmd === "personal_project_request" && request[1]?.request?.kind === "chat")) && client.hasCapability?.("alfred_chat_work_v1") !== true)
        throw new RequestNotSent("Update and reconnect to Alfred’s machine to answer in chat.");
      if ((cmd === "personal_decide_checked" || cmd === "personal_cancel_checked") && client.hasCapability?.("alfred_task_controls_v1") !== true)
        throw new Error("Reconnect to the machine that owns this task and refresh its approval.");
      if (cmd === "personal_project_request" && client.hasCapability?.("alfred_remote_projects_v1") !== true)
        throw new Error("Connect to an updated, paired host with full access to request project work.");
      if ((cmd === "personal_handoff_control" || cmd === "personal_task_lifecycle") && args?.expectedHostId !== undefined &&
          (!args.expectedHostId || client.hasCapability?.("alfred_worker_threads_v1") !== true ||
            (cmd === "personal_task_lifecycle" && client.hasCapability?.("assistant_task_lifecycle_v1") !== true)))
        throw new RequestNotSent("Reconnect to the updated machine that owns this conversation before changing the work.");
      if (cmd.startsWith("personal_handoff_") && client.hasCapability?.("assistant_conversation_handoff_v1") !== true)
        throw new Error("Update the assistant machine's service to use conversational handoffs.");
      if (cmd.startsWith("personal_avatar_") && client.hasCapability?.("assistant_avatar_generation_v1") !== true)
        throw new Error("This host does not support assistant avatar generation. Update the service, then reconnect.");
      if (cmd === "personal_project_delegate" && client.hasCapability?.("assistant_workspace_v4") !== true)
        throw new Error("This host does not support named assistant delegation. Update the owning host.");
      if (cmd === "personal_workspace_configure" && client.hasCapability?.("assistant_workspace_v4") !== true)
        throw new Error("This host’s Apex Deck service does not advertise assistant workspace settings support. Update the service on the assistant machine, then reconnect.");
      if (cmd === "personal_workspace_configure" && args?.folderGrant != null && client.hasCapability?.("assistant_project_folder_grant_v1") !== true)
        throw new Error("Update the assistant machine’s service, then reconnect to allow this project folder.");
      if (cmd.startsWith("assistant_")) client.requireCapability?.("assistant_delegation", "assistant delegation");
      if (cmd.startsWith("assistant_") && args?.mode === "isolated") client.requireCapability?.("assistant_isolation", "assistant isolated worktrees");
      const needsWorkspaceV3 = args?.mode === "read_only" || args?.spendLimitMicros != null
        || (Array.isArray(args?.workerProfiles) && args.workerProfiles.length > 0)
        || args?.action === "note" || args?.action === "set_budget" || args?.action === "resume_budget";
      if (cmd.startsWith("assistant_") && needsWorkspaceV3) client.requireCapability?.("assistant_workspace_v3", "assistant read-only tasks, routing and spend controls");
      if (cmd === "monitor_profile_update") client.requireCapability?.("monitor_profile_update", "Changing the assistant profile");
      if (cmd === "monitor_connect" || cmd === "monitor_watch_save" || cmd === "monitor_watch_stop") client.requireCapability?.("monitor_watch_v1", "Connecting a project without paid checks");
      return client.call(...request);
    },
    listen: async (event, cb) => client.on(event, cb),
    saveAttachment: (room, name, bytes) => client.call<string>("save_attachment", { room, name, data: toBase64(bytes) }),
    readAttachment: async (path, options) => {
      if (client.hasCapability?.("attachment_chunks_v1")) {
        let offset = 0;
        let output: Uint8Array<ArrayBuffer> | undefined;
        do {
          if (options?.signal?.aborted) throw new AttachmentAborted();
          const page = await client.call<{ data: string; total: number }>("read_attachment", { path, offset });
          if (!Number.isSafeInteger(page.total) || page.total < 0 || page.total > 200 * 1024 * 1024)
            throw new Error("Invalid attachment length.");
          if (!output && options?.confirmSize && !options.confirmSize(page.total)) throw new AttachmentDeferred(page.total);
          output ??= new Uint8Array(page.total);
          const bytes = fromBase64(page.data);
          if (page.total !== output.length || bytes.length > output.length - offset || (!bytes.length && offset < output.length))
            throw new Error("Attachment changed during read.");
          output.set(bytes, offset);
          offset += bytes.length;
          options?.onProgress?.(offset, output.length);
        } while (offset < output.length);
        return output.buffer;
      }
      const bytes = fromBase64(await client.call<string>("read_attachment", { path }));
      return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
    },
  };
}
