# Choose where an Apex agent lives

New desktop agents start on **This computer**. No VPS or pairing is required. The agent can work while its computer is awake and Deck is running. A VPS is optional if you want a machine that can stay online.

## Move an agent

1. Open the agent’s **Settings → Agent location** on the computer running it or the desktop that created it there or moved it there. Use **Manage machines** to pair another Mac, Windows PC or Linux VPS if needed. Both ends of the move must be online and updated. Each remote machine needs a full-access pairing with the desktop you’re using. A LAN token or SSH connection alone cannot authorize a move.
2. Choose a destination and a text provider configured there. Deck can use a saved provider, a detected agent on a machine with no saved profiles, or an eligible existing assistant’s provider. Check its sign-in on the destination. Moving does not copy credentials or change the other assistant.
3. Choose **Review move**. Finish outstanding work and approvals, stop active watches and disconnect iMessage first. Local-only agents, agents with endpoint restrictions and participants in shared Alfred sessions cannot use this transfer.
4. Review the destination, provider and history. Chat, memory, preferences, budget, spending history and schedule activity travel with the agent. The daily limit still accounts for worker spending and holds for unknown charges. History and files can contain private information. Projects, tasks, folder access, logins, approval grants and executable commands stay on their machine. Select any managed PNG, JPEG, WebP, text or PDF attachments you want to send. The total limit is 20 MB and may be lower when either machine has little room for the encoded history.
5. Confirm and choose **Move to** the selected machine. The original stays writable until the destination verifies a copy. If the original changes, discard the staged copy and review again. Deck makes the original read-only before activating the new copy. The new copy has its own ID and starts with read-only permissions. Review unsent drafts and grant folder access on the destination as needed.

Deck waits up to 30 seconds for each transfer reply. If the activation reply goes missing, Deck checks the saved move on both machines. It shows the new location only when the original is read-only and the destination has activated that same copy. If Deck cannot confirm the move, choose **Check both machines**. Checking never starts the agent again.

To replace an eligible schedule, grant a folder on the new machine. Reopen **Agent location**, select the schedule and enter a new executable and its arguments, one per line. Check the folder, command and interval, then choose **Propose in chat**. Approve each proposal separately in chat. Only future occurrences run. Other schedules move as history.

## Return or choose another location

Open **Agent location** on the active agent or choose **Choose another location** after a move. For example, after moving from a Mac to a PC, you can open Deck on the PC and move directly to a paired VPS while the Mac is offline. You can also use the Mac to coordinate that move if it has full access to both machines. The PC stays in charge until it signs the handoff. Earlier locations stay locked.

Choose **Return to previous location** and **Review return** to restore the previous copy using the desktop that coordinated that move. Finish work on the current machine and select new files to return. Deck verifies the latest chat, memory and selected files before the current machine stops. The previous copy stays locked until it receives the signed release. Previously active command schedules stay paused for review.

After the destination saves an active copy, it sends a signed receipt for that exact move. Only then can the frozen machine drop duplicate chat and memory text. It keeps the identity locked, with request IDs, local-only details, files, spending and memory changes needed for a verified return. If the receipt is lost, the full frozen copy stays in place until Deck can verify it. When the desktop that managed the move starts or reconnects with both machines, it requests the receipt again, even if the agent has since moved onward. If activation is still pending or you close the move dialog, Deck keeps checking while both machines stay connected. If a cleanup request goes unanswered for 30 seconds, Deck stops waiting for that reply. It checks the frozen move again before requesting another receipt. The delay between retries increases up to one minute. This retries cleanup only. It cannot activate, stop or return an agent. Both machines need a version of Deck that supports receipt recovery. Local records and transfer checkpoints still take space.

If the restore reply goes missing, Deck checks the saved return on both machines. If either is offline, reconnect and choose **Check both machines**. Once Deck verifies the return, you can open the restored agent. Checking never repeats the restore.

Once the restore is saved, Deck sends a signed receipt. The machine you left can then drop identical chat and memory from that visit while keeping the old identity locked. Local files and history with local-only details stay there. A lost receipt leaves the restored agent usable. The desktop that managed the return retries cleanup even if you close the dialog, reconnect later or move the agent again. It requests the signed receipt for that specific visit. A later move can stay active while Deck cleans up the earlier visit. If either machine runs an older version, Deck checks the saved visit on both machines before sending the receipt. If a later move blocks that check, the duplicate stays locked until Deck can verify the return. A new move on the same route still requires your confirmation.

## Recover an older agent on a headless Linux VPS

An agent created before Deck recorded its desktop may have no controller. A full pairing alone cannot claim it. For an eligible agent, **Agent location → Authorize this desktop → VPS administrator instructions** shows a separate JSON grant for this agent and desktop. Opening it makes no change.

1. The VPS administrator must verify the daemon user ID, host ID, public server and desktop endpoint IDs, agent ID and creation time, and current pairing revision independently against the installation and pairing records. Never put private keys or invitations in this file.
2. Install the verified JSON as `/etc/apex-deck/agent-owner.json`, readable by the daemon. The file and all parent directories must be owned by root, without symlinks or group or other write access. Use a regular file with one link and at most 4096 bytes. Restart the daemon. A managed route cannot use recovery.
3. Reconnect and choose **Check again**. After the destination picker appears, remove the grant file. The desktop stays recorded as controller for this agent. To revoke access, remove its pairing. A new grant cannot replace a saved creator, claim a transferred agent, or override sharing and privacy restrictions.

## Recover an interrupted move

Keep both machines’ saved data and pairing intact. Reconnect them and use **Resume an agent move** or **Check both machines** to review the last saved step. Reopening the dialog never authorizes a write. You can discard a staged copy before activation. If the original is already read-only, also restore it. If a file cannot be written, correct the file or disk problem and retry.

If you lose the destination before the original becomes read-only, choose **Stop move** to keep using the agent on its current machine. The staged data may remain there but cannot run. If you reconnect, discard that staged copy before moving there again.

Once the original is read-only, it stays locked if the destination cannot be checked. Do not downgrade either daemon or restore an independent backup while a move is in progress. Reconnect both ends of the interrupted move to finish it. A completed move can continue from its new location even if an earlier machine is offline.

## Managed installations with a fixed route

A configured administrator route restricts moves to the original two machines and uses separate confirmations for each step. The paired location picker applies when neither machine has a fixed route. An invalid or conflicting setting disables moves. Keep the same settings on both machines until a fixed move has returned. Removing them preserves the lock and prevents resuming that move until the route is restored.

Configure the same UTF-8 JSON object without a byte order mark on both machines before starting the daemons. Compare each public ID independently with the existing pairing. Use only one configuration source per daemon. Conflicting or unreadable settings disable moves.

- On Linux, set `APEX_ALFRED_TRANSFER_ROUTE` for the daemon process. The isolated fixture daemon and active Dev-HMR daemon can use this setting too. Packaged desktop daemons reject this variable.
- For a packaged desktop, an administrator can put `alfred-transfer.json` in the installed channel’s protected provenance directory. Stable uses `/Library/Application Support/Apex Deck Provenance` on macOS and `%ProgramData%\Apex Deck Provenance` on Windows. Nightly uses `Apex Deck Nightly Provenance` in the same parent folder. Keep the file under 16 KiB with the directory’s administrator ownership and access protections. User-writable files and symbolic links are rejected. On Windows, use SYSTEM or the Administrators group as the owner and grant the desktop account read access. Restart both daemons after installing the settings.

| Field | Value |
| --- | --- |
| `sourceHostId`, `destinationHostId` | The two authenticated host IDs from their daemon connections |
| `sourceEndpointId`, `destinationEndpointId` | The two machines' public iroh endpoint IDs |
| `sourceAssistantId` | ID of the original assistant on the computer |
| `profileAssistantId` | ID of a separate assistant on the destination whose text provider is already configured |
| `clientEndpointId` | The desktop client's public paired device ID on the Linux host |

Never supply a secret key, a token, a provider credential or an invitation. The destination's existing assistant remains separate. Its provider is used locally and the new assistant starts with read-only access.
