# CLI grant management on macOS

A script with an enrolled management key can create or revoke print grants.
Each enrollment authorizes `create`, `revoke`, or both. Using an existing
grant still takes only its ID. Adding `--yes` skips the interactive question.

1. In the provisioning account, run `apex grants keygen --key /private/path/ci.key`.
   This creates a new owner-only Ed25519 private key and prints its public key.
   Keep the private key outside workspaces. A Full-access agent or permitted
   command running as this user can read files available to the user. Where
   those processes are untrusted, isolate the provisioning credential from them.
2. A Mac administrator installs the public enrollment as
   `/Library/Application Support/Apex Deck Provenance/provisioners/ci.json`
   for the stable broker. Use a root-owned directory and regular file with
   no symlinks or group/other write permissions. The filename stem is the
   provisioner name. Replace the example UID, canonical paths, agent ID,
   and public key with the actual values.

   ```json
   {
     "uid": 501,
     "dataDir": "/absolute/path/to/data",
     "publicKey": "<public key printed by keygen>",
     "folder": "/absolute/path/to/workspace",
     "agent": "worker",
     "operations": ["create", "revoke"],
     "allow": ["run:npm test"],
     "maxTtlMs": 86400000,
     "maxRuns": 10,
     "allowNeverExpires": false,
     "allowUnlimitedRuns": false
   }
   ```

   Each allowed scope is an exact rule string. `maxTtlMs` and `maxRuns`
   bound finite choices. The two boolean fields independently permit open-ended
   choices. Optional `expiresAt` limits the enrollment itself (Unix time in
   milliseconds). The broker rereads the enrollment for each new management
   request. Removing it disables new issuance for this key. Existing grants
   remain usable until their own limits or revocation.
3. Run either command from a script. Successful redirected stdout contains
   the JSON result. Omitting `--yes` shows the request and asks for Yes/No
   in a terminal. For interactive creation, omitted grant fields are prompted.

   ```sh
   apex grants create --provisioner ci --key /private/path/ci.key --yes \
     --data-dir /absolute/path/to/data --folder /absolute/path/to/workspace \
     --agent worker --allow 'run:npm test' --expires 1h --max-runs 2
   apex grants revoke "$grant_id" --provisioner ci --key /private/path/ci.key \
     --data-dir /absolute/path/to/data --yes
   ```

Both CLI operations require a matching installed CLI and broker. The broker
verifies a fresh signature binding the enrollment name, UID, data directory,
and exact command. Revocation checks the target in the protected grant ledger.
The daemon claims the resulting one-use receipt through its usual path.
