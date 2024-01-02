# Nacre - A Perl coverage utility

Nacre is a fast and lightweight Perl coverage test runner and library.

> Nacre (/ˈneɪkər/ NAY-kər, also /ˈnækrə/ NAK-rə), also known as *mother of pearl*, is an organic–inorganic composite material produced by some molluscs as an inner shell layer. It is also the material of which pearls are composed. It is strong, resilient, and iridescent.

[Wikipedia](https://en.wikipedia.org/wiki/Nacre)

---

### Goals

I want a utility that can do coverage analysis on Perl code at least as well as `Devel::Cover` and it should be faster than `Devel::Cover` in collation of test runs. Especially over a larger testset.

### Roadmap

- [ ] flesh out binary interaction
  - [x] basic binary for direct testing
  - [ ] CLI opts
  - [ ] Output format
  - [ ] Error formatting
- [ ] Coverage for `PP` or Pure Perl code
  - [x] Find some upstream repos for coverage testing and comparison (more to be added later)
    - [Perl::Critic::Policy::PreferredModules](https://metacpan.org/dist/Perl-Critic-Policy-PreferredModules) by [ATOOMIC](https://metacpan.org/author/ATOOMIC).
  - [ ] Create basic test fixture for unit testing purposes with branches/conditions
  - [ ] Create and test Trace module
    - [ ] compare the code donated by [ATOOMIC](https://metacpan.org/author/ATOOMIC) to `Devel::Trace`
  - [ ] Branch/conditional coverage
- [ ] Coverage for `xs` code
  - [x] Find some upstream repos for coverage testing and comparison (more to be added later)
    - [B::Cow](https://metacpan.org/dist/B-COW) by [ATOOMIC](https://metacpan.org/author/ATOOMIC).
  - [ ] Does `Devel::Trace` or the donated tracer also trace `xs`?
  - [ ] What causes `Devel::Cover` to be able to capture the `xs` line numbers?
- [ ] Get the `Makefile` downloading the test repos for pipeline testing purposes
- [ ] Create a test pipeline
- [ ] Find a public large test set to compare the collation speed between `Devel::Cover` and `nacre`
- [ ] Create comparison charts of collation speeds vs number of contributing tests
