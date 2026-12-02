/** The CPU architecture spelling used by release manifests. */
export function daemonArchitecture(architecture) {
  switch (architecture?.toLowerCase()) {
    case 'x86_64': case 'amd64': return 'x86_64';
    case 'arm64': case 'aarch64': return 'arm64';
    default: return undefined;
  }
}

/** Select a unique, signed-payload descriptor. The installer verifies the payload itself. */
export function stableDaemonAsset(feed, os, arch) {
  const platform = os === 'Darwin' ? 'darwin' : os === 'Windows' ? 'windows' : undefined;
  const architecture = daemonArchitecture(arch);
  if (typeof feed?.version !== 'string' || !/^\d+\.\d+\.\d+$/.test(feed.version)
      || (feed.channel ?? 'stable') !== 'stable') {
    throw new Error('The Deck release list has an invalid version or channel.');
  }
  const matches = platform && architecture && Array.isArray(feed.bootstrapDaemons)
    ? feed.bootstrapDaemons.filter(entry => entry?.os === platform && entry.arch === architecture)
    : [];
  const asset = matches[0];
  if (matches.length !== 1 || typeof asset?.name !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(asset.name)
      || (os === 'Windows' && !asset.name.endsWith('.exe')) || typeof asset.sha256 !== 'string'
      || !/^[a-f0-9]{64}$/.test(asset.sha256) || !Number.isSafeInteger(asset.size) || asset.size <= 0) {
    throw new Error(`No verified ${os === 'Darwin' ? 'macOS' : os} daemon is available for this machine.`);
  }
  return { version: feed.version, name: asset.name, sha256: asset.sha256, size: asset.size };
}
