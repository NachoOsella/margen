---
categories:
  - "[[Pitches]]"
created: 2026-07-16
status: drafting
target_publication:
angle: The generation of note apps built on cloud AI in 2023 traded privacy for smart features. In 2026 that trade is no longer necessary. Local models good enough to summarize and search your notes now fit on a laptop, and the note app that ships them first will own the next five years of the category.
working_title: Your notes should not have to leave your laptop
---

For three years the smartest features in note apps have run on someone else's server. Semantic search, auto-summaries, "ask your notes" chat, all of it round-trips your journal to a data center. Users have made peace with this the way they made peace with cloud email, which is to say most of them stopped thinking about it.

That peace is about to break. A recent model in the 7 to 12 billion parameter range now runs on a two year old laptop with acceptable latency for the exact tasks note apps have been outsourcing. [Ollama](https://ollama.com) and a small handful of runtimes have made the local install a three-command exercise. The technical excuse for cloud-only AI features is now gone.

What is left is a business excuse. Cloud features are easier to meter, easier to gate behind a subscription, and easier to differentiate in a demo. Local features run on the user's silicon, which is expensive to develop against and impossible to charge per-request for. This is the actual reason your note app still calls out to a server, and it is worth writing about plainly.

The piece would trace the shift through three apps that have made the local turn (or refused it) and one that is quietly betting the whole product on it. Interviews with the founders of the last two would carry it.

- Hook: a real user quote from a privacy-conscious professional
- The technical shift: local models good enough for this specific job
- The three case studies
- The business excuse and who benefits from selling it
- The counterargument: sync, backup, and sharing get harder when the model is local
- Distribution: a two gigabyte model is a download decision
- Why local alone does not sell: better, not just private
