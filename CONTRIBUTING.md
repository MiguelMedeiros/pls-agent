# Contributing to pls-agent

Thanks for helping improve Private Law Society tooling for humans and AI agents!

## Branch workflow

- **`dev`** is the default active development branch. Open pull requests against `dev`.
- **`main`** tracks stable releases promoted from `dev`.

## Before opening a PR

Run the local checks that CI enforces:

```bash
# 1. Rust formatting, linting, and unit/compat tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 2. Web-app TypeScript compatibility suite
cd compat
npm install --ignore-scripts
npm run typecheck

# 3. Website (Next.js + TypeScript)
cd ../site
npm install
npm run typecheck
npm run build
```

## Guidelines

- **Conventional Commits:** use `feat:`, `fix:`, `docs:`, `ci:`, `refactor:`, `test:`, or `chore:` (with optional scope such as `feat(cli):` or `feat(site):`). Do not include AI co-author trailers.
- **TypeScript everywhere:** all Node and web code in `site/` and `compat/` must be written in strict TypeScript (`.ts` / `.tsx`).
- **Safety invariants:** never weaken preview-before-confirm (`--confirm`), testnet defaults (`bitcoin_testnet`), fee caps, or secret-key isolation in `pls-cli` or `skills/pls/SKILL.md`.
- **Wire compatibility:** changes touching contract hashing, Nostr events, or Taproot scripts must stay 100% compatible with `pls-bjp` and pass `compat/check.ts`.
