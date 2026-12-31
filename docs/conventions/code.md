# Code conventions

These apply to new and changed code. Existing code doesn't all follow them; leave unrelated code
alone. [Module design](../module-design.md) covers where code belongs and how large a file should
get.

## Functions

- Make a function body read as the algorithm: name the steps as functions and call them in order.
- Keep each function at one level of abstraction. Don't mix calls to named steps with the low-level
  detail of one of them; move the detail into its own function.
- Keep functions short enough to read in one screen. Split a long function by step, not at an
  arbitrary line.
- Write bodies as short paragraphs: setup, the operation, then the result.
- Keep match arms short. When an arm needs more than a line or two, call a function named for that
  case, so the match reads as a table of what happens.
- Push `if`s up and `for`s down: decide at the caller, and make a function work on a whole batch
  rather than call it once per item.
- Allow one way to fail per line. Bind the result of each fallible call to a named local rather than
  chaining several `?` steps in one expression.
- When rustfmt breaks an expression awkwardly, bind its parts to named locals or extract a function.
- Use iterators for transformations and plain statements for I/O and mutation, so side effects stay
  visible.

## Types and boundaries

- Order items for reading: a type with its impls, and callers before callees.
- Use enums for states and closed choices, not `bool`s or strings.
- Make tuning numbers named constants, with a doc comment saying what they control.
- Keep computation pure and push I/O and time to the edges, so the core tests without fakes.
- Add a trait or generic only for variation that exists now, such as a real backend and a test fake.
- Prefer boring, direct code. Two similar blocks that change for different reasons stay separate.

## Lints and panics

- Fix a warning at its source. If a lint is wrong for one item, use `#[expect(lint, reason = "...")]`
  rather than `#[allow]`.
- Don't use `unwrap` or `expect` outside tests unless the invariant is local and stated beside it.

## Changes

- Before changing messy or poorly tested behavior, add tests that pin what it does now.
- Simplify first, in a separate commit, then change the behavior.
- Make each commit build and pass its tests alone.
