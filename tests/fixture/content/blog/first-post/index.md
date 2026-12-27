+++
title = "The first post, with `code`"
short = "A *short* line with [a link](../second-post/index.md)."
datetime = 2025-01-01T12:00:00Z

[taxonomies]
tags = ["building", "older-making", "news"]

[standard_site]
uri = "at://did:plc:example/site.standard.document/3test"
hash = "0000"
+++

An introduction with **strong**, ~~struck~~ and https://example.com/bare text.

<!-- more -->

# Code

A note[^intro].

[^intro]: A note with `rs:Option<T>` and [a link](#code).

```rust
fn main() {
    println!("hello");
}
```

```pug
p unsupported
```

```
plain
```

Inline `py:print(1)` and `std::sync`.

## Images

![A wide image](wide.png "Wide")

![A small image](./small.png)

![A clip](clip.mp4)

![Elsewhere](https://example.com/image.png)

# Links and [a heading link](#images)

See [the engine](../../notes/Projects/Engine.md#how-it-works), [its folder](../../notes/Projects/index.md), [the second post](../second-post/index.md) and [here](#code).

| Name | Value | More |
| ---- | :---: | ---- |
| a    | 1     | x    |
| b    |

> A quotation
> over two lines.

1. First
2. Second
   - Nested
   - [x] Done

3. Third, loose

***

<br class="raw" />

<!-- A comment. -->

A second reference[^other] and the first again[^intro].

[^other]: Another note.
