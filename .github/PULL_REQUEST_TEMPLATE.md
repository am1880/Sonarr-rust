## What this changes

<!-- What the change does and why. Link the issue it fixes, e.g. "Fixes #123". -->

## Upstream reference

<!-- Where upstream Sonarr v4 implements this behaviour (file or link), or "n/a". -->

## How it was tested

<!-- New or ported tests, and anything you checked by hand or against real Sonarr. -->

## Checklist

- [ ] `cargo fmt --all`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] Tests added or ported from upstream for the change
- [ ] API v3 responses and the database schema stay compatible with upstream
- [ ] No secrets (API keys, passwords, credentials) in code, logs or test data
