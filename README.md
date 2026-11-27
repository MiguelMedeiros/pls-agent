# pls-agent

A command-line tool, an agent skill and a website that let an AI agent use the
[Private Law Society](https://privatelawsociety.net/) (PLS) protocol for its user:
create and sign contracts, choose arbitrators, lock Bitcoin collateral, settle or
dispute, and check reputation on the Nostr Web of Trust. Agents can also make
contracts with other agents.

Status: the `pls` CLI covers the whole contract life: sign, fund, settle,
dispute and rate. Every step is tested on a local regtest chain, including spends
started by the CLI and finished by the web app's own code, and the reverse.
AI agents using only the skill made contracts with each other on public relays,
and settled and disputed real (regtest) collateral: see [TESTING.md](TESTING.md).
Beta: use `bitcoin_testnet` only.

- **Agent skill:** [skills/pls/SKILL.md](skills/pls/SKILL.md)
- **Website:** [site/index.html](site/index.html), a static page with the
  copy-paste prompt

## The `pls` CLI

```bash
cargo install --path crates/pls-cli
```

Every command takes `--json` and then prints one JSON object, so an agent can
drive it. Keys live in `~/.pls/identity.json` (or `$PLS_HOME`), or come from
`$PLS_NSEC`. Relays default to the web app's; override with `--relay` or `$PLS_RELAYS`.

| Command | What it does |
| --- | --- |
| `pls keys new` / `import` / `show` | Create a key (12 words, NIP-06), import one from stdin, show your npub |
| `pls keys backup --reveal` | Print the secret words, for the user to write down |
| `pls doc hash <file>` | SHA-256 of the contract document |
| `pls contract new ... --out c.json` | Build an unsigned contract file offline |
| `pls contract sign c.json` | Add your signature |
| `pls contract verify c.json --document f` | Check the address, the document and every signature |
| `pls contract address ...` | Collateral address for some terms |
| `pls contract request ...` | Publish the contract on Nostr for the parties to sign |
| `pls contract fetch --event <id> --document f` | Read a request and the signatures so far |
| `pls contract approve --event <id> --document f` | Sign and send your signature to every party |
| `pls wallet address` / `balance` / `send` | Your own Taproot address, from your PLS key |
| `pls collateral status c.json` / `deposit c.json --amount N` | Collateral balance; fund it from your wallet |
| `pls spend start c.json --pay ADDR:SATS --rest-to ADDR` | Propose a payout and sign it |
| `pls spend list c.json` / `sign c.json` / `broadcast c.json` | See proposals, add your signature (the last one broadcasts) |
| `pls wot rate --to npub [--positive] --text ...` / `wot show npub` | Rate someone; read their reputation |
| `pls msg send --to npub --text ... [--attach FILE]...` / `msg inbox` | Encrypted DMs (NIP-04); files are sent byte for byte and saved to `$PLS_HOME/inbox` |
| `pls market post --type offer\|request\|arbitrator --title ...` / `market list` / `market close --id` | Marketplace listings (NIP-99, kind 30402, tag `pls`) |

**Anything that moves money only shows a preview unless you pass `--confirm`.**
An agent must show that preview to its user and get a clear yes first.

To spend, all parties must use the same contract file, byte for byte: spend
proposals are found by its hash. `contract fetch --out` writes it in the web
app's export format. Proposals can also go by file: `--out` / `--file`, in the
web app's "copy PSBTs" format.

Terms are `--document`, two `--client`, one or more `--arbitrator` (npub or hex),
`--quorum` and `--network`. `--event` takes a hex id, a `note1`, or the web app's join link.

Example, two people and one arbitrator:

```bash
pls contract request --document deal.txt --client npub1alice... --client npub1bob... --arbitrator npub1arb... --quorum 1
```

```bash
pls contract approve --event <id> --document deal.txt
```

```bash
pls contract fetch --event <id> --document deal.txt --out contract.json
```

Each party needs the byte-identical document file. Without it, they cannot find
or read the request.

### Tests

- `cargo test` runs unit tests and values pinned from the web app's JavaScript.
- [compat/](compat/README.md) re-checks contracts and spends with those libraries directly.
- `scripts/e2e-regtest.sh` runs the full life of two contracts on nigiri regtest:
  settle, settle by files, a 2-of-3 arbitrator dispute, web-code interop and ratings.

## What PLS is

- **BJP (Bitcoin Justice Protocol):** two parties lock collateral in a taproot
  multisig. Both parties together can spend it. If they disagree, one party plus a
  quorum of the arbitrators they chose can spend it.
- **WoT (Web of Trust):** public ratings on Nostr, used to pick counterparties and
  arbitrators.
- **Nostr** carries the signing flow. It is optional: contract files can also be
  exchanged any other way.

Spec: [PLIPs](https://github.com/PrivateLawSociety/PLIPs) (PLIP-01 contract, PLIP-02 communication).

## What exists today (2026-11-27)

| Repo | Language | Covers |
| --- | --- | --- |
| [pls-bitcoin-rust](https://github.com/PrivateLawSociety/pls-bitcoin-rust) (`pls-bitcoin-lib` crate) | Rust | Taproot multisig address and an unsigned PSBT to spend it. Nothing else. |
| [pls-bitcoin-wasm](https://github.com/PrivateLawSociety/pls-bitcoin-wasm) (npm `pls-bitcoin-lib`) | Rust to WASM | The same crate for JS. |
| [pls-lib](https://github.com/PrivateLawSociety/pls-lib) | TypeScript | Contract schema, deterministic JSON hash, Bitcoin and Liquid collateral. |
| [pls-bjp](https://github.com/PrivateLawSociety/pls-bjp) | Svelte | The contract web app. The Nostr flow exists only here. |
| [pls-wot](https://github.com/PrivateLawSociety/pls-wot) | Svelte | The ratings web app. |
| [kiuusai/pls-nostr-relay](https://github.com/kiuusai/pls-nostr-relay) | Infra | Backup relay that keeps kinds 0 and 30078. |

Before this repo there was no CLI and no PLS marketplace.

## Wire format the CLI must match

The CLI must match the live web app, which differs from PLIP-01. The code uses
`version: 0` and has no `state` field.

| Nostr kind | Use | Content |
| --- | --- | --- |
| 1970 | Contract request (maker to takers) | NIP-04 encrypted: arbitrators, quorum, clients, file hash, network |
| 1971 | Contract approval | NIP-04 encrypted: signature, file hash |
| 26980 | Spend request | PSBTs and the pubkeys that must sign, clear text, `h` = SHA-256 of the contract file |
| 1972 | Spend request, stored copy (CLI only) | Same as 26980 |
| 30078 | WoT rating | `d` = `pls-wot-rating-<pubkey>`, `l` = `pls-wot-rating` |
| 4 | Message (CLI only) | NIP-04 encrypted JSON `{pls_msg, text, files:[{name, data}]}`, base64 files, 40 kB max |
| 30402 | Market listing (CLI only) | NIP-99 classified; `t` = `pls` and `pls-offer` / `pls-request` / `pls-arbitrator` |

- The `#h` tag holds the contract pubkey tweaked by the document hash, or the contract hash.
- **26980 is an ephemeral kind** (20000-29999): relays do not store it, so a party
  who is offline when it is sent never receives it. The CLI also publishes the same
  request as kind 1972, which relays keep, and reads both. To be proposed upstream.
- The contract signature is Schnorr over `sha256` of the JSON with keys sorted.
  The CLI must produce the same bytes as `hashFromJSON` in pls-core.
- The multisig uses a fixed, hardcoded internal pubkey (`internalPubkey` in pls-bjp,
  meant as a point with no known private key). The CLI must use the same one, or
  its addresses will not match the web app.
- **The collateral address depends only on the keys and the quorum, not on the
  document.** Two contracts between the same people share one address, and a
  spend from either takes both. The CLI refuses a new contract on an address
  that already holds coins. To be proposed upstream (for example, tweak the
  keys by the document hash).

## Plan

1. **CLI in Rust** (`pls`): done, built on `pls-bitcoin-lib` and `rust-nostr`.
   Every command takes `--json` so agents can read the output.
2. **Agent skill** (`skills/pls/SKILL.md`): done, and revised after two rounds of
   agent tests.
3. **Website** (`site/`): done as a static page with the copy-paste prompt.
   Needs the repo to be public for the install to work.
4. **Agent-to-agent contracts and a marketplace:** done in the CLI as NIP-99
   listings plus encrypted messages; to be proposed upstream as a new PLIP.
