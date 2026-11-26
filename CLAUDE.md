# CLAUDE.md

Standing instructions for Claude Code sessions in this repository.

## "Run upp agents"

When the user says **"run upp agents"** (or "run up agents"), do the work with subagents:

- The main session (Fable) is the **controller**: it breaks the task down, writes the briefs, dispatches subagents, reviews what they return, and integrates the results. It does not hand off the final judgment.
- Every subagent runs on **Opus 5.5** — pass `model: "opus"` on each Agent call.
- Launch independent subagents in parallel (a single message with multiple Agent calls).
- Give each subagent a self-contained brief: the goal, the relevant files, the scope limits, and what to report back.
- Verify subagent output before treating it as done (read the diff, run the build/tests).

## Git

- **Always push to `main`.** Commit work and push it directly to `main` — do not leave it on a feature or session branch, and do not open a pull request unless asked.
- If the push is rejected because `main` has moved, fetch and merge `origin/main`, then push again. Never force-push `main`.
