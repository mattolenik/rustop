# Signal reactions: see them, add them, take them back

**Why.** The panel receives reactions but draws them as small dim glyphs after the time, without
saying whose they are, and none can be sent. Matt asked to see others' and add his own.

## What it does

- **Chips.** Under a message, one chip per emoji with its count, in the order they first came.
  Mine has an accent outline. Hovering names who reacted ("You" for me). `❤` and `❤️` are one emoji.
- **Add.** Hovering a message shows a smiley button beside it, which Tab also reaches. It opens a
  picker: ❤️ 👍 👎 😂 😮 😢 in a row, and under them a search field over every emoji by name or
  GitHub shortcode, listed as glyph and name. Enter takes the first result. Clicking someone
  else's chip adds the same one.
- **Replace and remove.** One reaction a person: a new one replaces mine. Clicking my own chip, or
  picking the emoji I already have, removes it.
- **Escape** closes the picker before anything else. A click outside it closes it too.
- **Sending** goes through `signald` (signal-cli's `sendReaction`). The chip changes when
  signal-cli has accepted it; a refusal shows in the panel's error line. While signal-cli is away
  nothing can be clicked. signald logs the reaction, so it survives a restart and reaches every client.
- The popup doesn't close on a click elsewhere while a search is typed or a reaction is on its way.

## Approaches

- **signald sends it** (chosen): it owns signal-cli and the history.
- The panel runs signal-cli itself: a second one competes with signald's for the account.
- **Emoji**: the common six alone was offered; Matt chose the full search as well. woodhouse has
  that search, so it moves to `rustop-common` and both use it. Rows with names, not a bare grid:
  egui draws some emoji as a box, and a name still says which it is.

## Not included

Colour emoji, skin-tone variants, notifications for reactions, blueferry-panel.
