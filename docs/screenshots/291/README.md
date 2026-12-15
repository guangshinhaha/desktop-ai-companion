# Screenshots for #291: Today and Tasks

Refs #291. These are screenshots of the real prototype build (`--features prototype,no-keychain`, in its own app bundle and its own temporary store) on made-up data. No real names, mail or accounts. Taken on Sun 13 Dec, about 3 pm, light mode. Only the app window was captured. The store and the build were deleted afterwards.

This folder shows the current screens only. It proposes no redesign.

## What the made-up data holds

| Item | Owner | State | Due |
|---|---|---|---|
| Reply to the sample budget query | you | open | yesterday (overdue) |
| Book the stand-in meeting room | you | open | today 4:32 pm |
| Prepare slides for the sample review | you | open | today 6:02 pm |
| Weekly sample status note | you | open, repeats every week | Mon 14 Dec |
| Order the made-up stationery | you | open | Wed 16 Dec |
| A sample list run stopped part way | you | open, "unknown outcome" | none |
| Follow up with the sample vendor | you | proposed by the assistant, from a chat turn | Fri 18 Dec |
| Draft the sample weekly summary | assistant | open, Working | Mon 14 Dec |
| Tidy the sample reading list | assistant | open, Waiting for your approval | Tue 15 Dec |
| Renew the sample library card | you | done | |
| Archive the old made-up notes | you | dismissed | |

## The shots

| File | On screen |
|---|---|
| `chat.png` | Chat, the page the app opens on. An empty conversation, the input row, and Memo's panel on the right. The panel has its own "Today" list: a progress bar ("0 of 2 done") and three items (the overdue one, then the two due today). Seeded chat turns exist in the store, but the app does not reload past turns, so the log is empty. |
| `today-1-top.png` | Today, whole list. Four groups in this order: Unknown outcomes (the stopped run), Overdue (the budget reply), Due today (room, slides), Proposals (the vendor follow-up). Each row says why it is there ("You added this", "Suggested from your chat"). Nothing the assistant owns is shown, and nothing due after today. |
| `tasks-1-top.png` | Tasks, top of the page. "Yours" holds seven rows: the three that Today also shows, the repeating note, the stationery, the vendor proposal and the stopped run. Then "The assistant's" starts, with both assistant items and their status (Working, Waiting for your approval). |
| `tasks-2-closed.png` | Tasks, scrolled to the bottom. The end of "Yours", "The assistant's", and "Closed": the dismissed note, the done library card, and the "Weekly sample status note" row that closed when it became a repeating series ("Now repeats every week"). |
| `settings.png` | Settings: hide names in notifications, quiet hours, muted reminders. Not about the item list. |

Not captured: dark mode (it needs the Mac's own appearance switched, which this run did not change).

## The question

What is the difference between Today's groups (Unknown outcomes, Overdue, Due today, Proposals) and Tasks's sections (Yours, The assistant's, Closed), and where do the two overlap?

Overlaps visible in these shots:

- The same row appears in both views. The budget reply, the room and the slides are in Today under "Overdue" and "Due today" and in Tasks under "Yours". The vendor proposal and the stopped run are in Today under "Proposals" and "Unknown outcomes" and in Tasks under "Yours", where they sit beside accepted to-dos with no label that sets them apart.
- Today is a time cut (what needs you now) and Tasks is an owner cut (yours, the assistant's, closed), but the headings do not say so. Both show Done, Snooze and Dismiss on the same rows.
- Today leaves out the assistant's own work unless it is due today. "Draft the sample weekly summary" (Working) and "Tidy the sample reading list" (Waiting for your approval) are only in Tasks.
- Memo's panel on the Chat page shows a third, smaller "Today" list.
- Tasks has no overdue or today marking beyond the small dot and the word "Overdue", so it is a date-sorted list with owner headings.

For Shin: which of these did you find unclear, or is it something not shown here (the names, where to hand a task to the assistant, the navigation)?
