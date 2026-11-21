// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis
//
// The PDF report (ADR-0012). Every word of content comes from
// sys.inputs.data, JSON built by report.rs, and is set as text: nothing
// a user wrote is ever evaluated as markup here.

#let d = json(bytes(sys.inputs.data))

#set document(title: d.title)
#set page(
  paper: "a4",
  margin: (x: 2cm, top: 2cm, bottom: 2.2cm),
  footer: context [
    #set text(7.5pt, fill: luma(90))
    #d.footer #h(1fr) #counter(page).display("1 / 1", both: true)
  ],
)
#set text(font: "Roboto", size: 9.5pt, lang: "en")
#show raw: set text(font: "Go Mono", size: 8pt)
#show heading.where(level: 1): set text(15pt)
#show heading.where(level: 2): set text(11.5pt)
#show heading: set block(above: 1.2em, below: 0.6em)

// Text with line breaks where the data has them.
#let lines(s) = s.split("\n").map(l => [#l]).join(linebreak())

#let rule = 0.4pt + luma(200)

// Two-column table of label / value rows.
#let facts(rows) = table(
  columns: (auto, 1fr),
  stroke: rule,
  inset: 5pt,
  ..rows.map(r => (text(weight: "bold", r.at(0)), lines(r.at(1)))).flatten(),
)

#heading(level: 1, d.title)
#facts(d.meta)
#text(fill: luma(60), d.note)

#heading(level: 2, "Summary")
#table(
  columns: (auto, auto),
  stroke: rule,
  inset: 5pt,
  text(weight: "bold", "Verdict"), text(weight: "bold", "Items"),
  ..d.verdicts.flatten().map(x => [#x]),
)

#if d.components.len() > 0 {
  heading(level: 3, "By component")
  table(
    columns: (auto, 1fr, auto, auto),
    stroke: rule,
    inset: 5pt,
    text(weight: "bold", "Component"),
    text(weight: "bold", "Title"),
    text(weight: "bold", "Catalogue"),
    text(weight: "bold", "Items"),
    ..d.components.flatten().map(x => [#x]),
  )
}

#for it in d.items {
  heading(level: 2, it.heading)
  facts(it.facts)
  block(
    fill: luma(246),
    inset: 6pt,
    radius: 2pt,
    width: 100%,
    breakable: true,
    grid(
      columns: (auto, 1fr),
      column-gutter: 8pt,
      row-gutter: 3pt,
      ..it.code
        .enumerate()
        .map(((i, l)) => (
          text(font: "Go Mono", size: 8pt, fill: luma(120), str(it.first + i)),
          raw(l),
        ))
        .flatten(),
    ),
  )
  heading(level: 3, "Discussion")
  if it.comments.len() == 0 {
    emph("No comments.")
  }
  for c in it.comments {
    block(stroke: (left: 1.5pt + luma(190)), inset: (left: 8pt, y: 3pt), width: 100%)[
      #text(weight: "bold", c.head) \
      #if c.deleted != none { emph(c.deleted) } else { lines(c.body) }
      #for r in c.revisions [
        \ #text(fill: luma(90), emph(r.head)) \
        #text(fill: luma(90), lines(r.body))
      ]
    ]
  }
}
