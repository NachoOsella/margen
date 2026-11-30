Formatting reference for the vault. Every construct below is used by a real note somewhere; this page collects them in one place so a renderer change has something to break.

## Lists

1. Capture
   1. Write the raw note in the daily file
      - One line per observation
      - No filing decisions yet
   2. Reread it the next morning
2. File
   - Link the note from [[index/active-projects|the active list]]
     - A project link if the work is moving
       1. Add the status to frontmatter
       2. Regenerate the dashboard
     - A reference link if the note is only evidence

- [x] Keep the parser and the reading view in step
- [ ] Add a fixture when a construct changes

## Text and links

An outdated dashboard row is a formatting problem, not a data problem. ~~The folder tree is the source of truth~~ The frontmatter is.

- Heading link: [[Welcome#Folders|the vault folders]]
- Aliased link: [[index/active-projects|the active list]]
- Plain link: [[2026-08-12]]

Strikethrough survives a round trip, and so does a footnote.[^why]

```sh
rg -l '^status: (drafting|outlining|pitched)$' Pitches | wc -l
```

[^why]: Footnotes render at the bottom of the reading view, not inside the editor.

## Math

Inline math stays inline: $E = mc^2$, and the same expression with a fraction, $\frac{a}{b}$, sits in the sentence.

$$
\int_0^1 x^2 \, dx = \frac{1}{3}
$$

## Diagram

![[margen-diagram.png]]

> [!warning]- Collapsed by default
> Long caution blocks start closed so a first read is not buried in caveats. The caret in the title reopens them.
>
> What goes in here: renderer parity notes, migration caveats, and anything a reader needs once rather than every time.

## Why keep this page

Because a formatting bug is easier to spot in isolation than inside a pitch draft. If a construct renders wrong here, it renders wrong in [[index/by-area]] as well.

#index #format
