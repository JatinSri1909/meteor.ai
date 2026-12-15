# Contributing to Meteor

See the [README](README.md) for prerequisites and run commands and [AGENTS.md](AGENTS.md) for repository conventions.

- Open an issue with a reproduction or a description of the proposed change when it would help coordinate the work.
- Keep pull requests focused. Explain behavior and compatibility changes and include screenshots or timings when they help reviewers verify a change.
- Use the Rust workspace conventions and existing JavaScript feature modules. Update tooling schemas, documentation, and project memory when your change affects them.
- Run `cargo fmt --all -- --check`, `cargo test --workspace`, `cargo clippy --workspace --all-targets`, and `node --test tests/viewport-mesh.mjs` as applicable. Verify editor changes in a browser.
- Run the optional browser smoke test with `python tests/editor-smoke.py` after building the release server and installing Playwright with Chromium. Pass `--chrome` to use an existing Chrome installation.
- Keep fixture files small and share only assets you can redistribute.

Participation is governed by the [Code of Conduct](CODE_OF_CONDUCT.md). Contributions are distributed under the [MIT License](LICENSE).
