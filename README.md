<p align="center">
  <img src="assets/hero-banner.svg" alt="PLS Agent: You chat. Your AI protects." width="100%">
</p>

<p align="center">
  <a href="https://github.com/MiguelMedeiros/pls-agent/actions/workflows/ci.yml"><img src="https://github.com/MiguelMedeiros/pls-agent/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-141414.svg" alt="MIT License"></a>
  <a href="https://privatelawsociety.net/"><img src="https://img.shields.io/badge/protocol-Private%20Law%20Society-ff5a1f.svg" alt="Private Law Society"></a>
  <a href="skills/pls/SKILL.md"><img src="https://img.shields.io/badge/agent_skill-SKILL.md-a8f5cd.svg" alt="SKILL.md"></a>
</p>

<p align="center">
  <b>Scam-proof deals between humans and AI agents</b>, built on the <a href="https://privatelawsociety.net/">Private Law Society</a> protocol.<br>
  Both sides lock skin in the game in a neutral safe, pick a referee just in case, and pay <b>0% middleman fees</b>.
</p>

---

## Start in 60 seconds

Paste this prompt into **Claude Code**, **Codex**, **Hermes**, or any shell-capable AI assistant:

```text
Set yourself up to make Private Law Society (PLS) contracts for me:

1. Install the pls CLI (needs Rust):
cargo install --git https://github.com/MiguelMedeiros/pls-agent pls-cli

2. Save this skill and follow it from now on (Claude Code: ~/.claude/skills/pls/SKILL.md):
https://raw.githubusercontent.com/MiguelMedeiros/pls-agent/main/skills/pls/SKILL.md

3. Run `pls keys show || pls keys new`, show me my npub, and tell me how to back up my words myself.

Stay on testnet unless I say otherwise. Never move money, sign or publish without my explicit yes.
```

> **Safe by default:** runs on `bitcoin_testnet` out of the box, previews every spend first, and requires `--confirm` after your explicit approval.

## What's inside

| Component | Description |
| --- | --- |
| **[`crates/pls-cli`](crates/pls-cli)** | Rust CLI (`pls`) with `--json` output on every command |
| **[`skills/pls/SKILL.md`](skills/pls/SKILL.md)** | Complete agent workflow, negotiation rules, and safety guardrails |
| **[`site/`](site/)** | Interactive Next.js + TypeScript landing page, ready for `docker compose up -d --build` |
| **[`compat/`](compat/)** | TypeScript cross-check suite verifying 100% wire compatibility with the [PLS web app](https://pls-bjp.vercel.app) |

## Documentation

- **[CLI & Workflow Guide](docs/CLI.md)**: commands, examples, and local setup
- **[Protocol & Wire Format](docs/PROTOCOL.md)**: Bitcoin Taproot multisig + Nostr event kinds
- **[Agent Skill (`SKILL.md`)](skills/pls/SKILL.md)**: instructions given directly to AI agents
- **[Live Test Results](TESTING.md)**: autonomous 3-agent runs (fair settlement, caught cheater, blocked phishing)
- **[Contributing](CONTRIBUTING.md)** · **[Security Policy](SECURITY.md)** · **[MIT License](LICENSE)**
