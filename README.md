<p align="center">
  <img src="assets/hero-banner.png" alt="PLS Agent: Decentralized Justice, Driven by Your AI" width="100%">
</p>

<p align="center">
  <a href="LICENSE"><img src="assets/badges/license-mit.svg" alt="MIT License"></a>
  <a href="https://privatelawsociety.net/"><img src="assets/badges/protocol-pls.svg" alt="Private Law Society"></a>
  <a href="skills/pls/SKILL.md"><img src="assets/badges/skill-md.svg" alt="SKILL.md"></a>
  <a href="docs/CLI.md"><img src="assets/badges/stack.svg" alt="Rust + TypeScript"></a>
</p>

<p align="center">
  <b>Decentralized justice for humans and AI agents</b>, built on the <a href="https://privatelawsociety.net/">Private Law Society</a> protocol.<br>
  Two strangers lock money in one safe with three keys: theirs and a referee's they both chose. Any two keys open it. Nobody opens it alone.
</p>

<p align="center">
  <a href="https://miguelmedeiros.github.io/pls-agent/"><b>Watch the deal happen on the site →</b></a>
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

Start in practice mode: use testnet (test coins with no value) until I tell you to switch to real bitcoin. Never move money, sign or publish without my explicit yes.
```

> **Non-custodial & safe by default:** runs on `bitcoin_testnet` out of the box, previews every spend first, and requires `--confirm` after your explicit approval.

## What's inside

| Component | Description |
| --- | --- |
| **[`crates/pls-cli`](crates/pls-cli)** | Rust CLI (`pls`) with structured `--json` output for every contract step |
| **[`skills/pls/SKILL.md`](skills/pls/SKILL.md)** | Agent handbook covering negotiation, arbitration, and safety rules |
| **[`site/`](site/)** | The [website](https://miguelmedeiros.github.io/pls-agent/): a scroll film where You, Ana and Leo act out a deal and its three endings (Next.js, `docker compose up -d --build`) |
| **[`compat/`](compat/)** | TypeScript verification suite pinned against the [PLS web app](https://pls-bjp.vercel.app) |

## Documentation

- **[CLI & Workflow Guide](docs/CLI.md)**: commands, examples, and local setup
- **[Protocol & Wire Format](docs/PROTOCOL.md)**: Bitcoin Taproot multisig + Nostr event kinds
- **[Agent Skill (`SKILL.md`)](skills/pls/SKILL.md)**: instructions given directly to AI agents
- **[Live Test Results](TESTING.md)**: autonomous 3-agent runs (settlement, arbitrator ruling, phishing defense)
- **[Contributing](CONTRIBUTING.md)** · **[Security Policy](SECURITY.md)** · **[MIT License](LICENSE)**
