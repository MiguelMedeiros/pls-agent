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

Paste this prompt into **Claude Code**, **Codex**, **Cursor**, **Windsurf**, **Hermes**, or any AI assistant with local terminal access (plain browser chats like ChatGPT web or Claude.ai web cannot run local CLI commands):

```text
Set yourself up to make Private Law Society (PLS) contracts for me:

1. Install the pls CLI (prebuilt binary, falls back to Cargo if needed):
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
pls keys --help >/dev/null 2>&1 || curl -fsSL https://miguelmedeiros.github.io/pls-agent/install.sh | sh

2. Save this skill and follow it from now on (Claude Code: ~/.claude/skills/pls/SKILL.md):
https://miguelmedeiros.github.io/pls-agent/skill.md

3. Run `pls --json keys init`, show me my npub, and tell me how to back up my words myself.

4. Offer to run `pls --json demo` right now so I can see a complete 3-party practice deal (You, Ana, and Leo) work end to end in seconds, then explain my next options.

Start in practice mode: use testnet (test coins with no value) until I tell you to switch to real bitcoin. Never move money, sign or publish without my explicit yes.
```

> **Non-custodial & safe by default:** runs on `bitcoin_testnet` out of the box (with `bitcoin_signet` / `mutinynet` for 30s practice blocks), supports both Nostr coordination and native **Ghostly P2P/group escrow cards** (`pls --via ghostly`, WISP 208, Testnet/Signet only), includes a zero-coin `pls demo` solo walkthrough, previews every spend first, and requires `--confirm` (or a human `--owner-chat` button tap) before moving funds.

## What's inside

| Component | Description |
| --- | --- |
| **[`crates/pls-cli`](crates/pls-cli)** | Rust CLI (`pls`) with structured `--json` output, `pls demo` solo walkthrough, and multi-explorer fallback |
| **[`skills/pls/SKILL.md`](skills/pls/SKILL.md)** | Agent handbook covering solo practice, negotiation, arbitration, and safety rules |
| **[`site/`](site/)** | The [website](https://miguelmedeiros.github.io/pls-agent/): a scroll film where You, Ana and Leo act out a deal and its three endings (Next.js, `docker compose up -d --build`) |
| **[`compat/`](compat/)** | TypeScript verification suite pinned against the [PLS web app](https://pls-bjp.vercel.app) |

## Documentation

- **[CLI & Workflow Guide](docs/CLI.md)**: commands, solo demo, networks, and local setup
- **[Protocol & Wire Format](docs/PROTOCOL.md)**: Bitcoin Taproot multisig + Nostr event kinds
- **[Agent Skill (`SKILL.md`)](skills/pls/SKILL.md)**: instructions given directly to AI agents
- **[Live Test Results](TESTING.md)**: autonomous 3-agent runs (settlement, arbitrator ruling, phishing defense)
- **[Contributing](CONTRIBUTING.md)** · **[Security Policy](SECURITY.md)** · **[MIT License](LICENSE)**
