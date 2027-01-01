# Signal inline replies: see what a message answers, and answer one

**Why.** The panel drops the quote of a reply, so it reads as an ordinary message, and no reply can
be sent. Matt approved this design, and chose inline replies over a thread view.

## What it does

- **Seeing.** Above a reply's own text: a bar, the quoted person's name ("You" for me) and up to
  two lines of what was quoted. A quoted picture is a small thumbnail from the original where the
  panel has it, else "Photo". signald has logged quotes all along, so old replies show too.
- **Jumping.** A click on a quote scrolls to the original and highlights it for a moment. Where the
  original is not among the messages shown (the newest 200), the quote can't be clicked.
- **Replying.** ↩ beside the smiley, on hover and by Tab. "Replying to <name>" and the quoted text
  show above the reply field until the message has gone out. × or Escape drops the quote and keeps
  what is typed; Escape again clears that, as now.
- **Sending.** With text, a picture or both, as any message. A refused send keeps the quote beside
  the draft and the picture. If the original has gone, signald refuses and says so.
- A quote belongs to its conversation, like the draft: opening another one drops it.

## Approaches

- **signal-cli's own quote** (chosen by Matt): phones show a reply as one.
- The quoted text put into the message: phones show it as plain text.
- The quote names the newest edit's timestamp, as Signal-Desktop does. A quoted picture is named by
  its type only: phones take the picture from their own copy of the original.

## Not included

A thread view, replies to stories, private replies to a group's message, mentions inside a quote.
