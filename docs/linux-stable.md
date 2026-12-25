# Linux Stable signing

`stable-linux.yml` builds and signs the full Linux Stable installers. It starts only by hand, from `main`, with the version to build and optionally a commit. It never publishes. The AppImages and signed installers stay on the run as artifacts for 30 days.

1. **Plan.** The commit must be on `main`, with Linux tests and builds that ran and passed on both architectures in `daemon.yml` (skipped ones don't count), have the requested version in `package.json`, and list a key under `stable` in [`linux-publisher-keys.json`](../crates/apex-provenance/linux-publisher-keys.json).
2. **Build.** Each architecture builds the Stable AppImage and an unsigned installer with the production broker. The finished app must open its window before anything can be signed.
3. **Sign.** This job alone can read `LINUX_STABLE_SIGNING_KEY`, from the `linux-stable-signing` GitHub environment. Only `main` can use the environment, and it waits for its reviewer's approval. The job runs no npm or cargo code.
4. **Verify.** Each installer's own broker checks the signature on its architecture.

Signing stops with an error when the secret is missing, or when its public half isn't listed under `stable` in the commit being built. There is no fallback, and the Nightly key is refused.

Keep a backup of the private key outside GitHub, because GitHub never shows a secret again. Rotation works as in [Linux Nightly](linux-nightly.md#publisher-key).

An installed Stable release has no update command yet: `apex-deck-install update` accepts only Nightly. Moving to a newer Stable release means `uninstall --purge` and a new install, which removes the approval history.
