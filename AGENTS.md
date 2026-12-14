# Repository Guidelines

## Build, Dependency, and Test Hygiene

These rules keep clean builds, incremental rebuilds, test runs, and disk usage fast. Most are enforced automatically by `tests/app/hygiene.rs` during `cargo test`.

- **No scratch junk in `target/` or the repository.** Put upstream repo clones, benchmark binaries, diffs, and ad-hoc build outputs under `/tmp`, never inside `target/` or the project tree.
- **Clean up worktrees immediately.** After merging a worktree branch, remove it (`git worktree remove <path> && git worktree prune`) and delete the merged branch (`git branch -d <branch>`).
- **Give each worktree its own copy of `target/`.** Copy the main checkout's, then clear marknext's own output so only the compiled dependencies carry over. Run this from the main checkout:

  ```bash
  cp -a --reflink=auto target <worktree>/target && (cd <worktree> && cargo clean --locked -p nsh-app-marknext)
  ```

  On btrfs the copy takes under a second and almost no disk space, and the first build compiles only marknext. Never point `CARGO_TARGET_DIR` at another checkout's `target/`: Cargo compares file times there and can run one branch's code in another.
- **Keep `default-features = false` on every `nsh-*` dependency** (including `[dev-dependencies]`). Default features on `nsh-engine` and `nsh-testing` pull QuickJS (`quickjs-jit-sys`), `nsh-js`, `nsh-updater`, `nsh-package`, and ~100+ extra crates into the graph.
- **Keep dependency DWARF disabled in dev/test builds.** `[profile.dev.package."*"] debug = false` with `[profile.dev] debug = "line-tables-only"` preserves full file:line backtraces while shrinking debug binaries from ~800 MB to ~130 MB and preventing linker swap thrashing.
- **Keep one integration test binary (`tests/app/`).** Add new integration tests as modules inside `tests/app/` (`tests/app/main.rs`), never as new top-level `tests/*.rs` files. Keep `[[bin]] test = false` and `[lib] doctest = false`.
- **Keep headless tests fast, parallel, and leak-free.**
  - Isolate each test with `TempDir` (dropped after `Headless`) and a per-test `EngineConfig::data_dir` so tests run concurrently and leave no files in `/tmp`.
  - Use `Clock::manual(...)` + `app.fast_forward(...)` instead of wall-clock sleeps for timer-driven behavior (autosave, watcher polls, search debounce).
  - Keep PTY tests deterministic: force `SHELL=/bin/sh` on Unix in the test harness and synchronize with explicit output handshakes rather than `sleep`.
  - Keep tests independent of the programs the machine has installed. CI runners have no AI agents on `PATH`, so a test that changes the Ask AI runner or an agent's settings lists its own runners in `settings.json` and sets `ai.use`, as `tests/app/settings.rs` does.

## Documentation

- **Update `README.md` whenever new, special features are added (or notable existing ones change).** If your change adds a distinctive user-facing capability, workflow, agent/AI integration, configuration option, or platform feature, update the relevant section of `README.md` in the same change so the project overview stays accurate. Keep `README.md` concise and focused on user-visible highlights rather than internal refactors.
- **Keep companion docs in sync** when affected: update `docs/KEYS.md` for new commands, default shortcuts, or editing/workspace behaviors, and `docs/INSTALL.md` for build, dependency, platform, or packaging changes.

## Fast Local Commands

- Unit tests only (~0.6 s): `cargo test --locked --lib`
- Full test suite (unit + headless UI + hygiene guardrails): `cargo test --locked`
- Release build: `cargo build --locked --release`
