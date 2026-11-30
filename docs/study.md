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

Each card has a stable ID with a block reference such as `^c-3f9a`. Editing the text must not reset its history. Before finalizing the format, test how to preserve the identity of multiple clozes in one block and both directions of a reversed card. Cards use the same rendering as notes for code, images, and LaTeX when available.

### Proposal: the tag gate and block ids

The table above lists formats without saying when a note holds cards. The PRD wording differs from this proposal, which follows Obsidian's Spaced Repetition plugin and the first `core-study` implementation:

- A note holds cards only when it is tagged `#flashcards` or a nested tag such as `#flashcards/biology`, in the body or in a frontmatter `tags` property. A note without the tag never produces a card, so an ordinary `==highlight==` elsewhere stays a highlight.
- `#flashcards/headings` additionally makes every heading a question and its section the answer. Heading cards are a Margen extension, and they add to the explicit cards instead of replacing them.
- A reversed multiline card (`??`) is not supported.
- A multiline answer ends at the next blank line, a top-level heading, or a line that starts an explicit card, so packed notes keep both cards. Code blocks, formulas and tables in the answer stay whole, and a `::` inside them is text.

Each card block carries one id such as `^c-3f9a`:

- Line, reversed and cloze cards take it at the end of their line. When the line ends in a hard break or is a heading it goes on its own line right after, because an id at the end would end the break.
- A standalone id line gets a blank line before the block that follows it, so it never turns indented code or a table into a paragraph, or joins the text of a setext heading. The exception is an id line written inside a paragraph after a hard break: there the paragraph continues on purpose.
- A multiline card takes it at the end of the last answer line, unless that line closes a code fence, table or list, in which case it goes on its own line after the answer, separated by a blank line so the block cannot absorb it.
- Heading cards always take it on its own line after the heading, which for a setext heading means after the underline, so the heading text and anchor do not change.
- The `?` marker of a multiline card never carries an id, and no id is ever written inside code or a formula. A card is dropped only when its boundary would split a code span that wraps lines; a card that contains a code span or a formula whole is kept.

A card is identified by its note path and block id, `<note path>#^<block id>`, such as `Notes/Locks.md#^c-3f9a`, plus what tells the block's cards apart. The second direction of a reversed card adds `#rev`. A cloze adds `#<hash of the blank text>`, so inserting or reordering blanks keeps the other blanks' history, while editing a blank's own text starts that blank over. Ids a note already holds are reserved before new ones are chosen. Each id line has one owner, and two cards that would share an id are reported as duplicates: the first card keeps the history and the duplicate is left out rather than silently sharing it.

## Reviews and exams

- **Daily session.** Show due cards and a configurable number of new ones, 20 by default. Reveal with Space and rate with `1` through `4`: Again, Hard, Good, Easy. FSRS schedules the next review. Users can open the source note and filter by subject, exam, or note.
- **Quick review.** Review cards from the open note without changing their schedule.
- **Exam.** Record a name, date, and scope defined by folders, tags, or notes. Calculate how many new cards to see per day, raise the retention target from 90% to 95% during the last week, and warn if the plan will miss the deadline. Show estimated workload and let users prioritize important notes.
- **Mock exam.** Run a timed test and show results by topic. Do not update FSRS.
- **Progress.** P1 adds an activity calendar, review streak, retention by subject, estimated workload, and topics with the most failed reviews.

## Persistence

Append review history to `.app/study/reviews.jsonl`. Each event records at least the card, date, rating, and device. Exams sync too. Never rewrite past reviews.

An append-only log does not prevent concurrent inserts from two devices. Keep both events, do not duplicate an event on retry, and give FSRS a stable order when rebuilding state. Define event identity and tie-breaking before finalizing the format.

Verify that editing a card preserves its history, that two offline devices can review and sync without losing events, and that quick reviews and mock exams do not change the schedule. Test the planner with fixed dates and an exam deadline it cannot meet.
