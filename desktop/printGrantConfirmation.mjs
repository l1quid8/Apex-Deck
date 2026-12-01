// Main displays exactly the local grant submitted for signing. Escape controls
// (including direction overrides) so a field cannot impersonate another row.
function field(value) {
  if (typeof value !== 'string' || !value) throw new Error('Incomplete print grant.');
  return JSON.stringify(value).replace(/[\p{Cc}\p{Cf}\u2028\u2029]/gu, char =>
    '\\u{' + char.codePointAt(0).toString(16) + '}');
}

export function printGrantConfirmation({ cmd, args }) {
  if (!args || typeof args !== 'object') throw new Error('Incomplete print grant.');
  const revoke = cmd === 'print_grant_revoke';
  let detail;
  if (revoke) {
    detail = 'Grant ID: ' + field(args.id) + '\n\nFuture runs using this grant will be refused.';
  } else {
    const { folder, agent, allow, expiresAt, maxRuns } = args;
    if (cmd !== 'print_grant_create' || !Array.isArray(allow) || !allow.length ||
        !(expiresAt === null || (Number.isSafeInteger(expiresAt) && expiresAt > Date.now() && Number.isFinite(new Date(expiresAt).getTime()))) ||
        !(maxRuns === null || (Number.isSafeInteger(maxRuns) && maxRuns > 0))) {
      throw new Error('Choose valid grant actions, expiry and run limit.');
    }
    const expiry = expiresAt === null ? 'Never expires' : new Date(expiresAt).toLocaleString();
    detail = [
      'Folder: ' + field(folder), 'Agent ID: ' + field(agent),
      'Allowed actions:', ...allow.map(rule => '  ' + field(rule)), '',
      'Expiry: ' + expiry, 'Run limit: ' + (maxRuns ?? 'Unlimited runs'),
    ].join('\n');
    if (allow.includes('full')) {
      detail += '\n\nFull access lets the agent run commands and change files anywhere your account has access.';
    } else if (allow.some(rule => rule.startsWith('run:'))) {
      detail += '\n\nApproved commands start in this folder and can access other files available to your account.';
    }
    if (expiresAt === null && maxRuns === null) detail += '\n\nThis grant works until you revoke it.';
  }
  return {
    type: 'question', message: revoke ? 'Revoke this print grant?' : 'Create this print grant?',
    detail, buttons: ['Cancel', revoke ? 'Revoke grant' : 'Create grant'], defaultId: 0, cancelId: 0,
  };
}
