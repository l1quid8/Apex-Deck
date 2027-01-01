# Choose where an Apex agent lives

New desktop agents start on **This computer**. No VPS or pairing is required. The agent can work while its computer is awake and Deck is running. A VPS is optional if you want a machine that can stay online.

## Move an agent

1. On the original desktop, open the agent’s **Settings → Agent location**. Use **Manage machines** to pair another Mac, Windows PC or Linux VPS if needed. Both machines must be online, updated and paired with full access. A LAN token or SSH connection alone cannot authorize a move.
2. Choose a destination and a text provider configured there. Deck can use a saved provider, a detected agent on a machine with no saved profiles, or an eligible existing assistant’s provider. Check its sign-in on the destination. Moving does not copy credentials or change the other assistant.
3. Choose **Review move**. Finish outstanding work and approvals, stop active watches and disconnect iMessage first. Local-only agents, agents with endpoint restrictions and participants in shared Alfred sessions cannot use this transfer.
4. Review the destination, provider and history. Chat, memory, preferences, budget, spending history and schedule activity travel with the agent. History and files can contain private information. Projects, tasks, folder access, logins, approval grants and executable commands stay on their machine. Select any managed PNG, JPEG, WebP, text or PDF attachments you want to send. The total limit is 20 MB and may be lower when either machine has little room for the encoded history.
5. Confirm and choose **Move to** the selected machine. The original stays writable until the destination verifies a copy. If the original changes, discard the staged copy and review again. Deck makes the original read-only before activating the new copy. The new copy has its own ID and starts with read-only permissions. Review unsent drafts and grant folder access on the destination as needed.

To replace an eligible schedule, grant a folder on the new machine. Reopen **Agent location**, select the schedule and enter a new executable and its arguments, one per line. Check the folder, command and interval, then choose **Propose in chat**. Approve each proposal separately in chat. Only future occurrences run. Other schedules move as history.

## Return or choose another location

On the original desktop, open **Agent location** for the moved agent or choose **Add a teammate → Resume an agent move**. Finish work on the destination and select any new files you want to return. Confirm **Move back to this computer**. Deck verifies the latest chat, memory and selected files here before the other machine stops. The original stays locked until it receives the signed release. Previously active command schedules stay paused for review.

Choose **Open agent here** to keep working locally, or **Choose another location** to move to another paired computer or VPS. Each switch goes through the original computer. A desktop cannot pull an unrelated agent created directly on a different machine.

## Recover an interrupted move

Keep both machines’ saved data and pairing intact. Reconnect them and use **Resume an agent move** or **Check both machines** to review the last saved step. Reopening the dialog never authorizes a write. You can discard a staged copy before activation. If the original is already read-only, also restore it. If a file cannot be written, correct the file or disk problem and retry.

Before the original becomes read-only, **Stop move and keep agent here** lets you cancel an unfinished transfer even if you lost the destination. The staged data may remain there but cannot run. If you reconnect, discard that staged copy before moving there again.

Once the original is read-only, it stays locked if the destination cannot be checked. Do not downgrade either daemon or restore an independent backup while a move is in progress. An unavailable machine cannot be bypassed by selecting another one.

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
