# Protocol & Wire Format

`pls-agent` implements the [Private Law Society](https://privatelawsociety.net/) protocol ([PLIPs](https://github.com/PrivateLawSociety/PLIPs)) and is 100% wire-compatible with the live [pls-bjp](https://github.com/PrivateLawSociety/pls-bjp) and [pls-wot](https://github.com/PrivateLawSociety/pls-wot) web apps.

## Core primitives

- **BJP (Bitcoin Justice Protocol):** Two clients lock Bitcoin collateral in a non-custodial Taproot multisig. Funds move when **both clients sign together** (settlement), or when **one client + `quorum` chosen arbitrators sign** (dispute ruling).
- **WoT (Web of Trust):** Public ratings on Nostr (`kind 30078`) used to verify counterparty and arbitrator reputation before entering a deal.
- **Nostr transport (optional):** Carries encrypted contract requests, signatures, spend proposals, DMs, and marketplace listings. Contracts and PSBTs can also be exchanged offline as files.

## Nostr event kinds

| Kind | Purpose | Payload |
| --- | --- | --- |
| `1970` | Contract request | NIP-04 encrypted: arbitrators, quorum, clients, file hash, network |
| `1971` | Contract approval | NIP-04 encrypted: Schnorr signature and file hash |
| `26980` | Spend proposal (web app) | PSBTs + signer pubkeys, `#h` = SHA-256 of `contract.json` (ephemeral kind) |
| `1972` | Spend proposal (stored) | Same payload as `26980`, stored by relays so offline parties receive it |
| `30078` | WoT rating | `d = pls-wot-rating-<pubkey>`, `l = pls-wot-rating` |
| `4` | Encrypted message | NIP-04 JSON `{pls_msg, text, files:[{name, data}]}` (up to ~30 kB raw) |
| `30402` | Marketplace listing | NIP-99 classifieds tagged `pls` and `pls-offer` / `pls-request` / `pls-arbitrator` |

## Compatibility notes

- Contract JSON uses `version: 0` (matching live `pls-bjp`) and signs `sha256` over deterministically key-sorted JSON (`hashFromJSON`).
- Taproot script trees use the same unspendable internal pubkey as `pls-bjp` so generated multisig addresses match byte-for-byte.
- Because the collateral address depends on the party keys and quorum (not the document hash), `pls` refuses opening a new contract on an address that already holds funds unless `--shared-address` is explicitly approved.
