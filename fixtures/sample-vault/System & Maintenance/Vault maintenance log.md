#maintenance

| Date | Change | Notes |
| --- | --- | --- |
| 2026-08-12 | Regenerated all dashboards | 30 day window, no warnings |
| 2026-08-01 | Archived two finished pitches | Files kept, rows removed from [[active-projects]] |
| 2026-07-19 | Moved four pitches to drafting | Threshold still 30 days |
| 2026-07-01 | Split `index` out of the root | One folder per dashboard |

## Commands

```sh
git -C "$VAULT" add -A
git -C "$VAULT" commit -m "vault: daily checkpoint"
```

The commit message convention is lowercase, one line, no period. Anything that needs a body gets a note in this folder instead.
