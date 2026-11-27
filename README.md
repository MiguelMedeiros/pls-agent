# pls-agent

A command-line tool, an agent skill and a website that let an AI agent use the
[Private Law Society](https://privatelawsociety.net/) (PLS) protocol for its user:
create and sign contracts, choose arbitrators, lock Bitcoin collateral, settle or
dispute, and check reputation on the Nostr Web of Trust. Agents can also make
contracts with other agents.

Status: research done, nothing built yet.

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

There is **no CLI**. No PLS marketplace exists either.

## Wire format the CLI must match

The CLI must match the live web app, which differs from PLIP-01. The code uses
`version: 0` and has no `state` field.

| Nostr kind | Use | Content |
| --- | --- | --- |
| 1970 | Contract request (maker to takers) | NIP-04 encrypted: arbitrators, quorum, clients, file hash, network |
| 1971 | Contract approval | NIP-04 encrypted: signature, file hash |
| 26980 | Spend request | PSBTs and the pubkeys that must sign |
| 30078 | WoT rating | `d` = `pls-wot-rating-<pubkey>`, `l` = `pls-wot-rating` |

- The `#h` tag holds the contract pubkey tweaked by the document hash, or the contract hash.
- The contract signature is Schnorr over `sha256` of the JSON with keys sorted.
  The CLI must produce the same bytes as `hashFromJSON` in pls-core.
- The multisig uses a fixed, hardcoded internal pubkey (`internalPubkey` in pls-bjp,
  meant as a point with no known private key). The CLI must use the same one, or
  its addresses will not match the web app.

## Plan

1. **CLI in Rust** (`pls`), built on `pls-bitcoin-lib`, `rust-nostr` and BDK.
   Port the contract, hashing and Nostr flow from TypeScript. Every command takes
   `--json` so agents can read the output.
2. **Agent skill** (`SKILL.md`): when to use each command, safety rules (for
   example, never move funds without the user's explicit yes), and how to guide a
   user through a contract.
3. **Website** with a copy-paste prompt that installs the CLI and the skill.
4. **Agent-to-agent contracts and a marketplace:** offers as Nostr events, to be
   proposed upstream as a new PLIP.
