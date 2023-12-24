# Nacre - A Perl coverage utility

Nacre is a fast and lightweight Perl coverage test runner and library.

> Nacre (/ˈneɪkər/ NAY-kər, also /ˈnækrə/ NAK-rə), also known as *mother of pearl*, is an organic–inorganic composite material produced by some molluscs as an inner shell layer. It is also the material of which pearls are composed. It is strong, resilient, and iridescent.

[Wikipedia](https://en.wikipedia.org/wiki/Nacre)

---

### Goals

I want a utility that can do coverage analysis on Perl code at least as well as `Devel::Cover` and it should be faster. Especially over a larger testset.

### Roadmap

- [ ] flesh out binary interaction
  - [ ] CLI opts
  - [ ] Output format
  - [ ] Error formatting
- [ ] Coverage for `PP` or Pure Perl code
  - [ ] Branch/conditional coverage
- [ ] Coverage for `xs` code
