# Testing conventions

A reader should see that a test is correct without working anything out. These apply to new and
changed tests; leave unrelated ones alone.

- Keep a test linear: set up, act once, compare whole values. It should read as documentation.
- Don't loop or branch in a test body. Use `rstest` cases that carry the expected values, and name a
  case when the name says something the values don't.
- Name a test for the behavior it proves, not the function it calls.
- Assert on values rather than booleans, so a failure shows what happened.
- Split unrelated assertions into separate tests, so one failure doesn't hide another.
- Give hard-to-read input, such as text with several kinds of quote, a named constant.
- Write expected values out. Never compute them with the code under test.
- Add a regression test with every bug fix, and check that it fails without the fix.
