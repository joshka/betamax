# AI policy

Using AI tools with Betamax is fine. I use coding agents to work on it too, which is why a pull
request usually isn't the most helpful thing to send.

Writing the code is rarely what holds a fix up. A patch encodes your view of how Betamax should
work, and I still have to work out whether it matches mine. What I can't get from an agent is what
happened when you used Betamax. So:

- **Send the problem, not the patch.** [Open an issue][issues] for a bug you hit, or for something
  you need and can't do. Confirming that someone else's bug affects you helps too.
- **Only report what you ran into.** Don't point a tool at the code and send what it finds, even if
  the findings are correct. That takes you no time, and takes me time for each one.
- **Check it yourself.** Reproduce the bug before you report it, and read what you post.

See [Contributing](CONTRIBUTING.md) for what to put in an issue. Coding agents should follow
[AGENTS.md](AGENTS.md).

[issues]: https://github.com/joshka/betamax/issues/new/choose
