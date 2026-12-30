// Ghostex Quick Compact, the half that runs inside Claude Code (server/src/acp/claude_in_place_compaction.rs
// writes this folder and the summary it reads). When Claude is about to compact, between two steps of a job
// or on a bare /compact, and Ghostex has a summary ready, this answers with that summary and every message
// since it was written, word for word. One still being written is waited for. Anything it is not sure about
// goes to `next(e)`: Claude compacts the usual way, and `said` tells the chat why.

// A message's rough size in tokens, erring high (3 characters each) so a tail that might not fit is refused.
const tokensOf = message =>
  Math.ceil(
    (message.text.length +
      (message.toolUses ?? []).reduce((sum, use) => sum + JSON.stringify(use.input ?? '').length, 0) +
      (message.toolResults ?? []).reduce((sum, result) => sum + (result.text ?? '').length, 0)) /
      3,
  )

// Every call in the tail has its one result there and no result answers a call the summary replaced.
const isWhole = tail => {
  const open = new Set()
  const seen = new Set()
  for (const message of tail) {
    for (const use of message.toolUses ?? []) {
      if (seen.has(use.tool_use_id)) return false
      seen.add(use.tool_use_id)
      open.add(use.tool_use_id)
    }
    for (const result of message.toolResults ?? []) {
      if (!open.delete(result.tool_use_id)) return false
    }
  }
  return open.size === 0
}

export const register = on => {
  // Tells Ghostex this Claude can compact in place; without it Ghostex moves idle chats the older way.
  on('session.start', async ($, e, next) => {
    const folder = await $.env.get('GHOSTEX_QUICK_COMPACT_DIR')
    if (folder) await $.fs.write(`${folder}/loaded`, '1').catch(() => {})
    return next(e)
  })

  on('session.compact', async ($, e, next) => {
    const isOurs = (e.trigger === 'auto' || e.trigger === 'manual') && e.agentId === undefined
    const folder = isOurs ? await $.env.get('GHOSTEX_QUICK_COMPACT_DIR') : undefined
    if (!folder) return next(e)
    const has = name => $.fs.exists(`${folder}/${name}`).catch(() => false)
    // `null` when it is not there: Ghostex can take a summary back at any moment, also right now.
    const read = async name => {
      try {
        return JSON.parse(await $.fs.read(`${folder}/${name}`))
      } catch {
        return null
      }
    }
    const say = word => $.fs.write(`${folder}/said`, word).catch(() => {})
    const usual = async why => {
      await say(why)
      return next(e)
    }
    if (e.instructions) return usual('words')
    if (!(await has('ready.json')) && (await has('preparing'))) {
      const wait = await read('wait.json')
      if (wait) {
        await say('waits')
        await $.process.run(wait, { timeoutMs: 600_000 }).catch(() => {})
      }
    }
    const ready = await read('ready.json')
    if (!ready) return usual('none')
    if (ready.session !== (await $.session.id())) return usual('moved')
    const cut = e.messages.findIndex(message => message.handle === ready.cut)
    if (cut < 0) return usual('moved')
    const tail = e.messages.slice(cut + 1)
    const size = ready.summaryTokens + tail.reduce((sum, message) => sum + tokensOf(message), 0)
    if (!isWhole(tail) || size >= ready.limit) return usual('moved')
    await say('took')
    return { messages: [{ role: 'user', text: ready.summary, toolUses: [] }, ...tail] }
  })
}
