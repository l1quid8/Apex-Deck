# Moving Alfred between two paired machines

This preview is disabled by default. Existing Mac and Windows assistants continue working locally. Use isolated test profiles and synthetic conversations while validating the preview.

## Configure a test pair

Both daemons must include remote support and already have paired identities. Use a signed Mac or Windows desktop and a paired Linux destination. Update both machines first. The desktop must have full paired access to the destination. A LAN token, SSH session or ordinary phone connection cannot perform a move.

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

## Review and move

1. Open the assistant's Settings and choose **Move or restore Alfred**. Check both machine names and the destination provider. Resolve pending work, approvals, integrations and active watches first. Disconnect iMessage. Local-only assistants and profiles with endpoint restrictions stay on their machine.
2. Review the counts. Conversation, memory and file contents may include private information. Choose individual managed PNG, JPEG, WebP, text or PDF attachments up to 20 MB in total. Both computers also need space for the encoded copy alongside their saved conversations. The usable limit can be much smaller. If the copy does not fit, leave the assistant on its current machine and select fewer attachments. The preview selects none by default. Other files, designs, project or folder grants, old approval records, login credentials and executable commands stay on their machine. Schedule timing and run counts move as history.
3. Prepare and send a test copy. The original continues accepting messages during this step. Each part is verified and large copies can resume after a disconnect. A changed source revision or a changed selected file requires a new copy. The destination cannot use the staged copy for chat or work.
4. Confirm **Make the original read-only**. The destination verifies the signed freeze receipt when you authorize activation. Check the destination provider and access before choosing **Activate on destination**. A new assistant ID keeps earlier clients' queued messages separate. After both identities match, review any old draft text and attach files again as needed.
5. Check the file verification receipts. To replace an eligible schedule, grant a folder in the new assistant’s settings first. Reopen **Move or restore Alfred**, select the prior schedule by ID and timing, then enter a new executable and its arguments, one per line. Review the folder, command and interval before choosing **Propose in chat**. The new schedule requires separate approval in chat. Resolve each proposal before reviewing the next one. It starts at a future occurrence. A declined replacement stays declined. Create other schedules directly in chat.

## Resume or return

Reopen **Move or restore Alfred** from Settings or **Add a teammate**. Choose **Check both machines** after a dropped connection. A copy can be discarded before activation. If the original is already read-only, also confirm the restore.

To return after activation, finish work on the destination, select any new managed attachments to return, then choose **Stop the destination**. The desktop receives the selected data in verified parts and checks the complete return copy before the destination stops. If the connection drops, check both machines and resume. If history or your selection changed, verify the new copy again. The original remains read-only until it receives the final release receipt. Check the final counts and restore the original. If writing a file fails during restore, keep the data on both machines and retry after fixing the file or disk issue. Returned history includes new messages, memory changes, finished operation records and schedule run counts. Receipts for verified files and proposed replacement schedules stay with the returned assistant. Previously active command schedules stay paused until reviewed.

If the destination cannot be checked, the original stays read-only. Keep the paired identities, configuration and saved data intact until both machines can reconnect. Removing the route setting disables the move controls and preserves the lock. Re-enable the same route to resume. Do not use a downgraded daemon or restore an independent backup on either side during a move.
