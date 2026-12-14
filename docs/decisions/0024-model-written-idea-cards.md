# 0024: Idea cards from the model can only propose

Status: built for #183 (`risk:high`: model adapter and the background service; line-by-line review pending in #195). Refs TD sections 2A, 2D and 2I, decisions 0017 (gate, cap, stop switch) and 0022 (nothing starts but by a press).

## Decisions

- **The officer presses, once per ask.** "Look for ideas" sits in the Feed (prototype main window only). One press is one model call, through `background::Gate::model_call`, so the stop switch and the 40-a-day cap of #175 apply. Nothing asks on launch, on a timer, on wake or when the canvas opens. This follows CLAUDE.md ("the assistant starts a task only when told") and decision 0022; the model sees the officer's to-do titles only when they ask.
- **What is sent: open to-do titles, nothing else.** The officer's own open or snoozed to-dos at the prototype's `personal` or `synthetic` level, newest first, at most 20, each at most 200 characters, with no series and no card pointing at them. No id besides the to-do's own number, no label, no account, no mail body (bodies are never stored). Anything at an officer level or `unknown` is not sent. The call runs as `personal`, through the same adapter and ceiling as chat and mail, with no tools.
- **One action, chosen by code.** A model-written idea may offer `set_schedule` and nothing else (`idea_model::ALLOWED`). The other words of TD 2A's closed set have no accept path yet, so a card offering them would be a button with nothing behind it. A new word needs its accept path first. The action stored is built from the allowed word and the to-do's id, never copied from the reply.
- **Checked twice, dropped never repaired.** The process checks the reply (`service/src/ideas.ts`) and the shell checks it again (`idea_model::check`), because the shell does not trust the process with what a model said. An idea passes only if its object has exactly `action`, `ref`, `title`, `why`; `action` is allowed; `ref` is a whole number that is in the list that was sent; the text is one line of plain words (no control, direction or zero-width characters), at most 80 and 120 characters. At most three ideas, one per to-do. Anything else is dropped and counted, never shown.
- **The shell's gate count decides, not the process's word.** Ideas are used only if the gate let exactly one call through and kept its reply. A refusal, a stop switch thrown while the call ran, or a process that returns ideas without ever asking leaves no card.
- **Cards are proposals.** They are `idea` items written as the assistant, so the store itself refuses any that would start open. They start `proposed`, never notify, and become a repeat only when the officer presses Every week or Every month (the path #182 built). The key `idea:model:set_schedule:<to-do id>` means asking again never makes a second card for a to-do, and a dismissed one stays dismissed.
- **One cap of three, shared.** At most three ideas are open in total, whoever made them. The rule-based pass (#182) fills only the slots model cards leave, and a model card is written only into a free slot. A model card whose to-do was done, dropped or made to repeat by hand expires with the reason "This to-do no longer needs a schedule".
- **Undo of an accepted repeat card is not offered** (#311 item 1). Undo would have reopened the card and left the series running. The store refuses it for any done `set_schedule` idea, and the Closed list shows no Undo on it. A dismissed card keeps its Undo.
- **History wording** (#311 item 2). A card closed only because three were already open says "Only three ideas are open at once". One brought back says "It applies again".

## Calls made for Shin (all easy to undo)

- **Manual press, not automatic.** Automatic asking would spend the shared cap of 40 without being told and send titles unasked. A later setting could add "once a day"; nothing here blocks it.
- **Only `set_schedule`.** Widening the list is one word in `ALLOWED` plus its accept path.
- **No Undo on an accepted repeat card** rather than an Undo that cancels the series. Cancelling a series is its own feature.
- **On the mock route the stand-in proposes the first listed to-do** (`mockIdeasRoute`, only for this prompt), so the whole path can be seen with no key. It is the route's stand-in for a model, not a rule.

## Limits

- The ceiling is the prototype's: the route takes `personal` and `synthetic` only. Real to-dos are real personal data. No real account or real data goes through this until Shin has chosen the account, TD Section 9 is done and the reviews owed in #195 are done.
- The model can still write a misleading title or reason. The officer reads the card before pressing anything, and the card names the to-do it is about only through the title the model wrote; there is no link or address on it.
- The to-do titles sent are not logged. The process's stderr holds metadata only (route, level, counts).
