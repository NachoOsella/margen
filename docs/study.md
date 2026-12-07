# Study mode

Study mode starts in Phase 2. Flashcards live in notes, and review history lives in the same vault. Margen can rebuild each card's state from that history.

## Cards in Markdown

| Format | Example or rule | Priority |
| --- | --- | --- |
| Single-line question and answer | `What is a mutex? :: A mutual exclusion lock` | P0 |
| Multiline | A question, a line with `?`, and an answer up to the next blank line. | P0 |
| Cloze | `The TCP handshake has ==3== steps`. Supports multiple blanks per line. | P0 |
| Reversed | `Mutex ::: Mutual exclusion lock`. Generates two cards. | P1 |
| From headings | With `#flashcards`, each heading is a question and its contents are the answer. | P1 |
| Image occlusion | Hide areas of a diagram. | P2 |

Each card has a stable ID. Editing a card must not reset its history, and an ID never moves to a different card. Cards use the same rendering as notes for code, images, and LaTeX when available.

### Proposal: the tag gate and block ids

The table above lists formats without saying when a note holds cards. The PRD wording differs from this proposal, which follows Obsidian's Spaced Repetition plugin and the first `core-study` implementation:

- A note holds cards only when it is tagged `#flashcards` or a nested tag such as `#flashcards/biology`, in the body or in a frontmatter `tags` property. A note without the tag never produces a card, so an ordinary `==highlight==` elsewhere stays a highlight.
- `#flashcards/headings` additionally makes every heading a question and its section the answer. Heading cards are a Margen extension, and they add to the explicit cards instead of replacing them.
- A reversed multiline card (`??`) is not supported.
- A multiline answer ends at the next blank line, a top-level heading, or a line that starts an explicit card, so packed notes keep both cards. Code blocks, formulas and tables in the answer stay whole, and a `::` inside them is text.

### Card identity

Notes are never written by a study session. Starting one reads notes only, so an open tab, a dirty buffer or an external edit is never touched.

- An id already written in a note (`^c-3f9a` at the end of a card line or alone on the line after it) is read as is. Margen does not add one.
- A card without one gets an id such as `s-1f3a9c2b`, recorded in `.app/study/cards.tsv`. A line holds the note path, the card kind, the position among the note's cards, the id, and the escaped question and answer, separated by tabs. The file is only appended to.
- The review log key is `<note path>#^<id>`. The second direction of a reversed card adds `#rev`. A cloze adds `#<hash of the blank text>`, so reordering blanks keeps the other blanks' history, while editing a blank's own text starts that blank over.

Each session matches the cards of a note to the recorded ones in this order, and a recorded id goes to at most one card:

1. Question and answer both unchanged: the card keeps its id, wherever it moved. Identical cards first take the record at their own position, so editing one copy never hands its id to the other.
2. Otherwise, a card of the same kind at the same position whose question or answer is unchanged keeps its id, but only when it is the one unmatched card in the note that shares either text with the record. If two cards share a side with it, the match is ambiguous: none of them takes the id, they get new ids and the old history stays unassigned. Both passes run over the whole note before any id is assigned. Rewording a question while the answer and place stay keeps the history, and so does rewording an answer.
3. Anything else is a new card with a new id. Changing both texts, or both in a card that moved, starts that card over, and the old history stays in the log.

Duplicate texts do not inherit by order: with `Q :: First` and `Q :: Second`, editing the first question leaves the second card on its own id. Reversed cards and cloze lines only match when their text is unchanged. A damaged or deleted `cards.tsv` costs the lookup: cards get new ids and start over.

An older build wrote `cards.tsv` lines of three fields: note path, a hash of the card kind, question and occurrence, and the id. Those lines stay in the file and are read for migration only. A card takes such an id when its question is unique in the note, unchanged, and no current-format line records the id; it is then recorded again in the current format. Cards whose question repeats in the note do not migrate, because the old hash told them apart by order. Migration never writes a note.

## Flashcards from a folder with AI

On desktop, right-click a folder and choose **Flashcards from a folder**, or use the same action in the AI sidebar. Enter optional instructions such as `Focus on definitions and use short answers`, then choose **Generate flashcards**. Margen sends the folder's Markdown notes, including subfolders, to ChatGPT one note at a time. Cards follow the language of their source unless you ask for another language.

Review the suggestions and uncheck any you don't want. **Save to AI Flashcards** adds the selected cards to `AI Flashcards.md` at the root of the vault. Suggestions from a single note go to the same file. Each group links to its source note. Study mode reads the AI cards from the central file; handwritten cards stay where they are.

## Reviews and exams

- **Daily session.** Show due cards and a configurable number of new ones (`[study] new_cards_per_day`, 20 by default). Reveal with Space and rate with `1` through `4`: Again, Hard, Good, Easy. FSRS schedules the next review using `[study] desired_retention` (0.90 by default). Users can open the source note and filter by subject, exam, or note.
- **Quick review.** Review cards from the open note without changing their schedule.
- **Exam.** Record a name, date, and scope defined by folders, tags, or notes. Calculate how many new cards to see per day, raise the retention target from `desired_retention` (90% by default) to `[study] exam_retention` (95% by default) during the last week, and warn if the plan will miss the deadline. Show estimated workload and let users prioritize important notes.
- **Mock exam.** Run a timed test and show results by topic. Do not update FSRS.
- **Progress.** P1 adds an activity calendar, review streak, retention by subject, estimated workload, and topics with the most failed reviews.

### Implemented in the app

- **Filters and the source note.** The planner (`Study: Open exams and progress`) has a subject field: comma-separated folders (`Bio/`), tags (`#exam`, nested tags included, body or frontmatter) and notes (`Cells.md`). Review starts today's session over the matching notes. Quick review takes every card in them. During a card, `o` or the note path closes the session and opens the note at the card's line.
- **Session controls and interval previews.** Scheduled review sessions display FSRS projected next intervals (`1d`, `3d`, `2w`, etc.) under each rating button (`1`–`4`), show the card's kind (`Q&A`, `Reversed`, `Multiline`, `Cloze`, `Heading`) and maturity (`New`, `Learning`, `Mature`), and allow skipping/deferring an unrated card to the end of the queue with `s` (or the **Skip** button) without modifying `reviews.jsonl`.
- **Decks and right-sidebar inspector.** The Study Hub auto-discovers decks by top-level folder and `#flashcards/<subtag>` nested tags with mastery bars and one-click Review/Quick actions. Notes containing cards also display a clickable flashcards badge in the view header and a **Flashcards** tab in the right sidebar (`study:flashcards-panel`) that reads the active note from memory and jumps to any card's line.
- **Quick review.** `Study: Quick review of this note` takes every card of the open note in note order. Ratings are counted in memory and never reach `reviews.jsonl`.
- **Exams.** An exam has a name, a `YYYY-MM-DD` date and a subject. The planner lists each one with its countdown, coverage progress bar, the new cards per day the plan needs, the reviews due today, and a warning when the pace exceeds the configured `new_cards_per_day` limit (20 by default) or the date has passed. Existing exams can be edited inline (appending a replacement line with the same `id` to `exams.jsonl`). Reviewing an exam uses its pace as a floor for the new-card limit and `exam_retention` in the final week. Exams also support prioritized notes (`priority_notes`), which appear first in the exam queue and can be added or removed from the exam planner.
- **Mock exam.** Up to 30 cards from the exam's subject, in an order fixed for the day, with one minute per card. Again counts as wrong and any other rating as right. The summary shows the score by note and the unanswered cards when the time ran out. Nothing is written to the log.
- **Progress.** The planner shows the day streak, reviews today, retention over the last 30 days (reviews after a card's first that were not Again), cards by state (new, learning, mature at an interval of 21 days or more), and the notes with the most Again ratings (with direct **Review** and **Open** actions). It also renders a 12-week activity calendar heatmap, observed retention grouped by subject folder, and a 30-day workload forecast stacked bar chart (including overdue cards on day 0 and exam markers on the axis).

## Persistence

Append review history to `.app/study/reviews.jsonl`. Exams live in `.app/study/exams.jsonl`, one JSON object per line with `id`, `name`, `date` and the subject's `folders`, `tags` and `notes`. Editing appends a new line for the id and removing appends `{"id":…,"deleted":true}`, so the file is only appended to and two devices' lines merge. Each event records at least the card, date, rating, and device. Exams sync too. Never rewrite past reviews. A rating is appended by the study worker, never on the UI thread: the card shows as saving and the next rating waits for the write. A failed write keeps the card on screen with the error and a retry (`r`). A rating that is not in the log stays in memory after Escape: a bar with Retry and Discard stays on screen, starting a session retries it, and closing the window is held back (and completes by itself once the log holds it) until it is written or the user discards it. On macOS, Quit from the menu, Cmd+Q, the Dock, logout or shutdown does not ask the window to close, so the app's quit request holds it back the same way and the app quits once the log holds the rating. A quit nothing can hold back (a Windows logoff, or a close that skips the request) writes the unsaved ratings on the UI thread as the window goes.

An append-only log does not prevent concurrent inserts from two devices. Keep both events, do not duplicate an event on retry, and give FSRS a stable order when rebuilding state. Define event identity and tie-breaking before finalizing the format.

Verify that editing a card preserves its history, that two offline devices can review and sync without losing events, and that quick reviews and mock exams do not change the schedule. Test the planner with fixed dates and an exam deadline it cannot meet.
