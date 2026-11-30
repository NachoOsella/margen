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
