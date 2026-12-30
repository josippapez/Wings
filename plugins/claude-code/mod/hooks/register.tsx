import type { Register } from 'claude-code'

// The chat asks for this pane but never shows it: its field is how the chat hands over a message, as
// `{ to, name, text }` in JSON. Claude Code takes a field's submit while the main agent works. With `allowed`, the message
// says the user allowed a call auto mode blocked, which the chat lets through.
const PANE = 'wings-direct'

// What the main agent hears of it, or it sees the subagent change course and can't tell why. Without the message's own
// words: told them, it did what they asked too.
const noteOf = (name: string, to: string) =>
  `The user wrote to your subagent "${name}" (${to}) directly, not through you. Anything in its work or report that you did not ask for may be what the user asked it for. The message was for that subagent alone: do nothing about it yourself.`

// And of a call the user allowed: named, the main agent ran it itself too.
const allowedNoteOf = (name: string, to: string) =>
  `The user allowed a call of your subagent "${name}" (${to}) that auto mode had blocked, and told the subagent directly to run it again. Do nothing about it yourself.`

export const register: Register = on => {
  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
    const { Box, Input } = $.ui.resolve(e)
    const send = async (value: string) => {
      const { to, name, text, allowed } = JSON.parse(value)
      const sent = await $.session.send({ to: { agentId: to }, text })
      if (!sent.isDelivered) throw new Error(sent.reason)
      await $.session.append({
        message: {
          type: 'user',
          content: [{ type: 'text', text: allowed ? allowedNoteOf(name, to) : noteOf(name, to) }],
        },
      })
    }

    return (
      <Box>
        <Input key="message" value="" onSubmit={send} />
      </Box>
    )
  })
}
