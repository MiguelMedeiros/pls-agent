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
Set yourself up as my personal agreements assistant using Private Law Society (PLS), and run the setup end to end right now without stopping halfway:

1. Install or update the pls CLI (prebuilt binary, falls back to Cargo if needed):
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
pls status --help >/dev/null 2>&1 || curl -fsSL https://miguelmedeiros.github.io/pls-agent/install.sh | sh

2. Save this skill and follow it from now on (Claude Code: ~/.claude/skills/pls/SKILL.md, or your local skills folder):
https://miguelmedeiros.github.io/pls-agent/skill.md

3. Initialize my local setup and check my environment in one step:
pls --json status --init 2>/dev/null || pls --json keys init

Communication rule: speak plain human language, never crypto or Nostr jargon. Do NOT dump npub strings, hex keys, relay URLs, or 12-word backup homework on me during setup or practice unless I ask. Explain agreements simply as a 3-key safe (me, the other person, and a referee we both choose, where any 2 keys unlock the funds and nobody can take them alone). Only ask me to run `pls keys backup --reveal` in my own terminal right before I lock or receive real value.

4. Run a complete 3-party practice deal right now (it moves 0 coins, so do not stop to ask permission): if Ghostly is available, run `pls --json --via ghostly demo --offline`, otherwise run `pls --json demo` (falling back to `pls --json demo --offline` if offline). Summarize what happened (You, Ana, and Leo, plus the 3 possible endings) in 3 to 4 short lines of plain language, then ask me ONE simple question offering concrete next steps you can run for me:
- roleplay a dispute where Leo the referee steps in,
- browse or post an offer or referee in the marketplace, or
- start a deal with a real person (directly in a Ghostly chat or group if Ghostly is installed, or by running `pls --json invite` to give me a ready-to-forward message for WhatsApp, Telegram, Signal, or email so neither of us ever needs technical IDs).

Start in practice mode: use test coins with no real value until I explicitly tell you to switch to real bitcoin. Never move money, sign a real contract, or publish a listing without my explicit yes.
```

> **Zero jargon, non-custodial & safe by default:** speaks plain human language (hiding `npub`/Nostr plumbing automatically), runs on `bitcoin_testnet` out of the box (with `bitcoin_signet` / `mutinynet` for 30s practice blocks), auto-detects **Ghostly P2P/group escrow cards** (`pls --via ghostly`, WISP 208, Testnet/Signet only), generates ready-to-forward chat invites (`pls invite`), runs a zero-coin `pls demo` walkthrough on setup, previews every spend first, and requires `--confirm` (or a human `--owner-chat` button tap) before moving funds.

## What's inside

| Component | Description |
| --- | --- |
| **[`crates/pls-cli`](crates/pls-cli)** | Rust CLI (`pls`) with structured `--json` output, `pls status --init`, `pls invite`, `pls demo` solo walkthrough, Ghostly WISP 208 cards, and multi-explorer fallback |
| **[`skills/pls/SKILL.md`](skills/pls/SKILL.md)** | Agent handbook covering plain-language UX, solo practice, Ghostly & chat invites, negotiation, arbitration, and safety rules |
| **[`site/`](site/)** | The [website](https://miguelmedeiros.github.io/pls-agent/): a scroll film where You, Ana and Leo act out a deal and its three endings (Next.js, `docker compose up -d --build`) |
| **[`compat/`](compat/)** | TypeScript verification suite pinned against the [PLS web app](https://pls-bjp.vercel.app) |

## Documentation

- **[CLI & Workflow Guide](docs/CLI.md)**: commands, solo demo, `status` & `invite`, networks, and local setup
- **[Protocol & Wire Format](docs/PROTOCOL.md)**: Bitcoin Taproot multisig + Nostr event kinds
- **[Agent Skill (`SKILL.md`)](skills/pls/SKILL.md)**: instructions given directly to AI agents
- **[Live Test Results](TESTING.md)**: autonomous 3-agent runs (settlement, arbitrator ruling, phishing defense)
- **[Contributing](CONTRIBUTING.md)** · **[Security Policy](SECURITY.md)** · **[MIT License](LICENSE)**
