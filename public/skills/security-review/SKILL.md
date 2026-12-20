---
name: security-review
description: Check defensive authorization, data exposure and permission boundaries in proposed changes using local fixtures.
---

# Security Review

## Map authority before reviewing controls

Identify who requests the action, who owns the resource and which trusted component performs the effect. List the data crossing each boundary. Determine where identity comes from and which fields a caller can influence. Compare the required permission with the permission actually checked at the operation.

Trace denial as carefully as success. Check for writes, background jobs, notifications, cached results or logs that survive rejection. Review what happens when a permission is revoked while work is queued. Use synthetic data and isolated tests. Keep credentials and private content out of reports.

## Example — shared workspace export

Create fixture members with owner and viewer roles. Confirm the owner can export a sample workspace. Invoke the same application service as the viewer with a synthetic owner-only workspace ID. Check the denial, absence of a generated file and absence of a queued export. Removing the button only tests presentation.

If an export waits in a queue, establish whether policy requires current access at execution or a grant captured at submission. Document unresolved policy choices before prescribing behavior.

## Report the boundary

For each gap, name the actor, protected effect, missing check and smallest defensive test. Distinguish demonstrated impact from hypothetical reach. State which roles, service paths and environments were checked and which remain unknown.
