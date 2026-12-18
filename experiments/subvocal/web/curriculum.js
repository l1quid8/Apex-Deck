import { normalize } from './model.js'

// Short, whole commands grouped by the broad lip shapes they exercise.
const foundation = [
  ['move the window', 'bring it closer', 'look over there', 'leave it open'],
  ['stop right there', 'put it back', 'pick this up', 'tap the button'],
  ['open the menu', 'close the panel', 'show me more', 'hide that now'],
  ['go to settings', 'turn it off', 'make it smaller', 'send it again']
]

export const sensitive = /(?:\b(?:password|passcode|secret|api[\s_-]*key|access[\s_-]*token|bearer|apx_sk_\w+|sk-[a-z0-9_-]{12,}|credential|ssn|social security|credit card|bank account)\b|\b[\w.+-]+@[\w.-]+\.\w+\b|\b(?:\+?\d[\d ().-]{7,}\d)\b)/i
const userTag = /^\s*(?:\[user\]|user|you)\s*:\s*(.*?)\s*$/i
const instruction = /^(?:please\s+)?(?:open|close|move|bring|put|pick|tap|click|press|show|hide|go|turn|make|send|stop|start|keep|leave|switch|select|save|delete|find|search|wait|scroll|copy|paste|run|check|add|remove|use|try|tell|remind|set|give|take|look|come|help|cancel|undo|redo|zoom|pan|rotate|write|read|review|focus|repeat|speak|say|mouthe?)\b/i

function cleanPhrase(value) {
  if (typeof value !== 'string') return ''
  const label = normalize(value)
  if (!/\p{L}/u.test(label) || /[\p{Cc}\p{Cf}<>]/u.test(label) || label.length > 70 || label.split(' ').length > 9 || sensitive.test(label)) return ''
  return label
}

function personalPhrases(personal, phrases) {
  const counts = new Map()
  if (typeof personal === 'string') {
    for (const line of personal.split(/\r?\n/)) {
      const match = line.match(userTag)
      if (!match) continue
      const label = cleanPhrase(match[1])
      if (!label || !instruction.test(label)) continue
      counts.set(label, (counts.get(label) || 0) + 1)
    }
  }
  const ranked = [...counts].sort((a,b) => b[1]-a[1]).map(([label]) => label)
  const direct = Array.isArray(phrases) ? phrases.map(cleanPhrase).filter(Boolean) : []
  const seen = new Set()
  return [...ranked, ...direct].filter(label => {
    if (seen.has(label)) return false
    seen.add(label)
    return true
  })
}

/** Build a local-only set of short phrases for the requested coach mode. */
export function curriculum({mode, personal = '', phrases = [], focus = [], round = 0} = {}) {
  if (mode === 'foundation') {
    const offset = Number.isInteger(round) && round >= 0 ? round : 0
    const start = offset % foundation.length
    return Array.from({length: 3}, (_, i) => foundation[(start+i) % foundation.length][Math.floor(offset/foundation.length) % foundation[0].length])
  }
  if (mode === 'personal') return personalPhrases(personal, phrases).slice(0, 4)
  if (mode === 'adaptive') {
    const available = new Set(Array.isArray(phrases) ? phrases.map(cleanPhrase).filter(Boolean) : [])
    const ordered = [...(Array.isArray(focus) ? focus : []), ...available]
    const seen = new Set()
    return ordered.map(cleanPhrase).filter(label => {
      if (!label || !available.has(label) || seen.has(label)) return false
      seen.add(label)
      return true
    }).slice(0, 4)
  }
  return []
}
