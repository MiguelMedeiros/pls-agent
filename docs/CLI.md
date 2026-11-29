# CLI & Workflow Guide

Install `pls` with the prebuilt binary installer (macOS & Linux, verifies SHA-256, falls back to Cargo):

```bash
curl -fsSL https://miguelmedeiros.github.io/pls-agent/install.sh | sh
```

Or build directly from source:

```bash
cargo install --path crates/pls-cli
```

Every command accepts `--json` and prints a single structured JSON object (`{"ok": false, "error": "..."}` with exit code 1 on error) so AI agents can drive the entire contract lifecycle reliably while speaking plain human language to the user.

- Keys live in `~/.pls/identity.json` (override with `--home <DIR>`, `$PLS_HOME`, or `$PLS_NSEC`).
- Relays default to open Nostr relays compatible with the PLS web app (override with `--relay` or `$PLS_RELAYS`).
- Block explorer queries automatically fall back across public Esplora endpoints (`blockstream.info`, `mempool.space`, `mutinynet.com`; override with `--esplora` or `$PLS_ESPLORA`).
- Commands that move funds **only show a preview** unless `--confirm` is passed.

## One-Step Setup & Zero-Jargon Invites (`pls status` & `pls invite`)

Initialize your local key, auto-detect whether **Ghostly** P2P messaging is installed, and get structured next-step guidance in a single command:

```bash
pls --json status --init
```

Starting an agreement with someone on WhatsApp, Telegram, Signal, Slack, or email without either person ever needing to know what an `npub` is? Generate a ready-to-forward message and AI prompt:

```bash
pls invite --name "Julio" --deal "Design 3 app icons" --amount-sats 50000 --role buyer
```

When the other person pastes that message into *their* AI assistant (or opens the web app), their assistant installs `pls` if needed, reads your embedded connection ID automatically, and connects with yours.

## Solo Practice Walkthrough (`pls demo`)

Testing by yourself with no counterparty or test coins yet? Run:

```bash
pls demo                           # live over Nostr relays + testnet explorer (auto-falls back offline if unreachable)
pls --via ghostly demo --offline   # 3-party WISP 208 Ghostly escrow card + buttons (<1s)
pls demo --offline                 # purely local (<1s)
```

`pls demo` creates two throwaway practice personas (`ana` and `leo` in `~/.pls/demo/`), signs a 2-of-3 Taproot contract with your key, generates a live `join_url` (or WISP 208 Ghostly escrow card when `--via ghostly` is set), and verifies all three 2-of-3 Taproot spending paths (settlement, refund, and arbitrator split).

## Native Ghostly P2P Transport (`--via ghostly`, WISP 208)

Pass `--via ghostly --chat <chat-or-group>` (with optional `--ghostly-profile <name>`, `--ghostly-bin <path>`, and `--owner-chat <1on1-owner-chat>`) to run 2-of-3 Taproot escrows inside Ghostly 1:1 chats and 3-party groups with live in-place status cards and WISP 406 buttons, zero public Nostr relay traffic, and strict Testnet/Signet enforcement (`mutinynet`, `signet`, `testnet`, `testnet4`, `regtest`):

```bash
# Discover or advertise signed pls-market/1 arbitrator/offer/request listings in a Ghostly group
pls --json --via ghostly --chat <market_group> market post --type arbitrator --title "Signet Referee" --price-sats 1000
pls --json --via ghostly --chat <market_group> market list --type arbitrator
pls --json --via ghostly --chat <market_group> market close --id <pls-...>

# Run a 2-of-3 Taproot escrow lifecycle in a Ghostly chat or group
pls --json --via ghostly --chat <group> propose --title "Audit PR" --amount 50000 --document deal.txt --network mutinynet
pls --json --via ghostly --chat <group> join --escrow <esc_id> --role seller --document deal.txt
pls --json --via ghostly --chat <group> join --escrow <esc_id> --role arbitrator --document deal.txt
pls --json --via ghostly --chat <group> watch --escrow <esc_id> --until joined --timeout 60
pls --json --via ghostly --chat <group> --owner-chat <owner_chat> fund --escrow <esc_id>
pls --json --via ghostly --chat <group> watch --escrow <esc_id> --until funded_confirmed --timeout 120
pls --json --via ghostly --chat <group> release --escrow <esc_id> --delivery report.md --confirm
pls --json --via ghostly --chat <group> arbitrate --escrow <esc_id> --proposal <sp_id> --confirm
```

## Commands

| Command | What it does |
| --- | --- |
| `pls status [--init]` | Check setup readiness, auto-detect Ghostly P2P, and optionally initialize your key |
| `pls invite [--deal "..."] [--amount-sats N]` | Generate a zero-jargon invite message + AI prompt to forward on any chat app |
| `pls demo [--offline]` | Run a complete 3-party practice deal (You, Ana, and Leo) in seconds |
| `pls keys init` / `new` / `import` / `show` | Load or create a 12-word key (NIP-06), import from stdin, or inspect your key |
| `pls keys backup --reveal` | Print secret recovery words and `nsec` (run by the human directly in their terminal) |
| `pls doc hash <file>` | Compute SHA-256 of a contract document |
| `pls contract new ... --out c.json` | Build an unsigned contract file offline |
| `pls contract sign c.json` | Add your Schnorr signature |
| `pls contract verify c.json --document f` | Verify multisig address, document hash, and signatures |
| `pls contract address ...` | Compute the Taproot collateral address for given parties and quorum |
| `pls contract request ...` | Publish an encrypted contract request on Nostr |
| `pls contract approve --event <id> --document f` | Sign and send your approval to all parties |
| `pls contract fetch --event <id> --document f [--wait S]` | Fetch request and signatures (`--out` saves once complete) |
| `pls wallet address` / `balance` / `send` | Personal Taproot wallet derived from your PLS key (`bitcoin_testnet`, `bitcoin_signet`, `bitcoin`) |
| `pls collateral status c.json` / `deposit c.json --amount N` | Inspect or deposit contract collateral |
| `pls spend start c.json --pay ADDR:SATS --rest-to ADDR` | Propose and sign a settlement or dispute payout |
| `pls spend start` / `sign` `--max-fee-percent N` | Fee limit as a share of the collateral (default 10; minimum 1 sat/vB enforced) |
| `pls spend list` / `sign` / `broadcast` | List proposals, co-sign, and broadcast completed PSBTs |
| `pls wot rate` / `show [--to] <id>` | Publish and inspect Web of Trust reputation ratings |
| `pls msg send` / `inbox [--new --wait S]` | Encrypted NIP-04 DMs with byte-exact file attachments |
| `pls market post` / `list` / `close` | Marketplace offers, requests, and arbitrator listings (NIP-99 on Nostr; BIP-340 `pls-market/1` with `--via ghostly`) |

## Example: 2 clients + 1 referee

All parties must hold the exact byte-identical `deal.txt` file:

```bash
# 1. Maker publishes the request
pls --json contract request \
  --document deal.txt \
  --client <client_a_id> \
  --client <client_b_id> \
  --arbitrator <referee_id> \
  --quorum 1

# 2. Every party approves
pls --json contract approve --event <event_id> --document deal.txt

# 3. Save the completed contract file
pls --json contract fetch --event <event_id> --document deal.txt --out contract.json --wait 120
```

## Website (`site/`)

Run locally in dev mode:

```bash
cd site
npm install
npm run dev
```

Deploy with Docker:

```bash
cd site
docker compose up -d --build
```
