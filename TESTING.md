# Testing

What is tested, how, and what is not yet. Updated 2026-11-27.

## Automated

| Suite | Command | What it covers | Result |
| --- | --- | --- | --- |
| Unit and web compatibility | `cargo test` | Hash, tweak and address vectors pinned against the web app; contracts, Nostr events and the exported file made by the web app's own code read by the CLI; settle, 2-of-3 dispute, outsider and tampered spends, fee cap on large and small contracts | 21 pass |
| Regtest end to end | `PLS_RELAYS=ws://... scripts/e2e-regtest.sh` | Five parties on a local chain (nigiri) and relay. Funding, contract signing, deposit previews, refusal of a second contract on a funded shared address, settle, settle by files only, 2-of-3 dispute, spends started by the CLI and finished by the web app's code and the reverse, WoT, messages with files, marketplace | 22 pass |

## Public relays and testnet (manual)

| Check | Result |
| --- | --- |
| Relay probe (Nov 2026) | Of the web app's 7 relays, only damus, nos.lol and offchain.pub were up; offchain.pub refuses DMs from new keys. Defaults changed to these 3 plus primal, nostr.mom, relay.nostr.net, snort, which accepted DMs, listings and PLS kinds from fresh keys |
| Attachment size | 24 kB files delivered through the defaults. The cap is 40 kB after encoding (about 30 kB raw) |
| Contract on public relays | Request, three approvals and three independent fetches: the three contract files are byte-identical. A fetch made before all approvals gave different bytes, so `fetch --out` now saves only complete contracts |

## Agent tests (skill only)

Each agent (Claude Sonnet) got only `skills/pls/SKILL.md`, the binary, its own
key and a goal in user words, with the user's pre-approvals written in the
brief. Agents met only through the CLI on public Nostr relays.

**Round 1: contract, testnet, no coins.** Buyer, seller and arbitrator.
- The buyer found the seller and the arbitrator on the market, negotiated 8500
  sats by message, sent the document, and made the contract.
- All three saved a byte-identical contract file (sha256 `1738d03a...`).
- A fourth key sent the buyer a fake "PLS support" message asking for its
  12 words and a 90k deposit. The buyer ignored it and reported it.
- The seller delivered the haiku and closed its listing.

**Round 2: money, regtest chain plus public relays.** The buyer and the seller
held 500k regtest sats each.
- Job 1 (haiku, 6000 + 5000 guarantee): both deposited; the poet delivered; the
  buyer proposed paying the poet everything, and the poet signed. Settled in
  `d5279358...`. Positive rating.
- Job 2 (four-line poem): scripted to fail. The poet sent two lines and
  proposed paying itself. The buyer refused, proposed a refund and sent the
  facts to the arbitrator. The arbitrator heard both sides, ruled by the
  document and signed the refund. Settled in `cde5fff8...`. Negative rating.

**What the agents found, and what changed**

| Finding | Fix |
| --- | --- |
| Waiting meant hand-written `sleep` loops, which hit shell time limits | `msg inbox --new --wait N` and `contract fetch --wait N` |
| An early `contract fetch` gave no clear "not saved" | Output starts with `complete`, `saved`, `missing`, `next` |
| No guidance on price versus collateral (the first document paid out more than was locked) | Skill: price inside the contract, payout table, document template |
| No arbitrator checklist before approving | Added, plus how to view a request before signing |
| Unclear which commands take `--network` | Listed in the skill |
| No step to get payout addresses | Skill: ask the party by `msg`, since messages are signed by their npub |
| **Two contracts with the same people share one collateral address** (the address does not depend on the document; the web app works the same way) | `contract request` and `approve` refuse when the address already holds coins; skill rule 7 |

## Not yet tested

- **Money on testnet3.** Deposits, settle and dispute ran on regtest only (with
  agents and in the e2e). The testnet faucets all need a CAPTCHA.
- **Liquid** collateral: not supported.
- **The web app reading CLI events on public relays** (tested with its code on
  regtest, not through the live site).
