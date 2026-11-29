---
title: Sample document
tags: [demo, mermaid]
---
# Finder Preview sample

Some **bold**, _italic_, ~~strike~~, `inline code` and a [link](https://example.com).

- [x] Parquet
- [x] JSON / YAML trees
- [ ] Something else

| Format  | View          | Notes            |
|---------|:-------------:|-----------------:|
| Parquet | table         | first 500 rows   |
| JSON    | tree / text   | foldable         |

> A blockquote with a footnote.[^1]

## Tagged mermaid fence

```mermaid
flowchart LR
  A[Finder] -->|Space| B(Quick Look)
  B --> C{Format?}
  C -->|parquet| D[Table]
  C -->|json/yaml| E[Tree]
  C -->|md/mmd| F[Rendered]
```

## Untagged fence that is mermaid

```
sequenceDiagram
  participant F as Finder
  participant X as Extension
  F->>X: preview(file)
  X-->>F: HTML
```

## Regular code

```rust
fn main() { println!("hello"); }
```

<script>alert('this must not run')</script>
<b onclick="alert(1)">sanitised html</b>

[^1]: The footnote.
