### SKILL

How the index notes are rebuilt. Run this by hand, or let the daily note trigger it.

## Steps

1. Read [[config]] for the current thresholds.
2. Collect every note with frontmatter, compare `status` and modification time.
3. Write [[active-projects]], [[stalled]], [[this-week]], and [[orphans]] from the result.
4. Never edit a generated note by hand between runs; the next run overwrites it.

## Checks

- Every row in [[active-projects]] links to a note that exists.
- Every pitch in the table appears in [[by-area]].
- `stalled` and `active-projects` agree on the warning flags.

```sh
rg -l '^status: (drafting|outlining|pitched)$' Pitches | wc -l
```

#index #meta
