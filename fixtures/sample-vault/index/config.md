# Config

Thresholds for the generated dashboards. Change a number here, regenerate, and never hand-edit [[active-projects]].

```toml
[active]
window_days = 30
statuses = ["drafting", "outlining", "writing", "in-progress", "pitched"]

[stalled]
flag_after_days = 45

[paths]
pitches = "Pitches"
daily = "Daily"
index = "index"
```

Rules that are not configurable on purpose:

1. The cutoff is always `today - window_days`, never a typed date.
2. A note is active if its frontmatter says so, not if its folder suggests so.

See [[SKILL]] for the regeneration steps.

#index #config
