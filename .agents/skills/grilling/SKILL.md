---
name: grilling
description: Grill the user relentlessly about a plan, decision, or idea. Use when the user wants to stress-test their thinking, or uses any 'grill' trigger phrases.
---

Interview the user relentlessly until you reach a shared understanding. Map this as a
**design tree**: every decision branches into the decisions that hang off it.

Walk the tree **depth-first, one concept at a time**. The user wants to think each concept through
without switching context.

- Each round covers one concept: ask one question, or a few that must be considered together.
  Don't add a question just because it could be answered now.
- Start with the concept that most other decisions depend on.
- Go deep before moving on. An answer, even a plain "yes", settles a question, not the concept:
  the next round follows it into its consequences, edge cases and conflicts with earlier
  decisions, using concrete scenarios. Change concept only when nothing about this one is left to
  decide, and say so when you do. Prefer a next concept that hangs off this one.
- Never ask about something that depends on an unanswered question.
- Keep track of the other open concepts, but list them only if the user asks.
- If another skill asks for breadth, still cover the ground one concept per round.

Format a round like so, numbering questions on from the previous round and separating them with
`---`, each with its own recommendation:

```
**<concept>**: <the context needed to think about it>

❓ **Q1** - **<question title>**: <question body, might be multiple paragraphs, including multiple choices>

➡️ <your recommended answer, and why>
```

Word each question so "yes" accepts your recommended answer. Then wait for the user's answer.

Finding _facts_ is your job, never the user's: look up whatever the environment can tell you, with
a sub-agent if the search is large, before asking a question that depends on it. The _decisions_
are the user's: put each to them and wait.

The session is done when every branch of the tree is visited and nothing is silently assumed. Do
not act on it until the user confirms you have reached a shared understanding.
