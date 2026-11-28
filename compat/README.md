# Web App Compatibility Check

The Rust CLI must produce the exact same bytes as the [pls-bjp](https://github.com/PrivateLawSociety/pls-bjp) web app so contracts, signatures, and PSBTs interoperate across humans and AI agents.

`check.ts` verifies:

- Multisig Taproot address via `pls-bitcoin-lib` (WASM)
- Deterministic signed digest (`hashFromJSON`)
- Every Schnorr signature (`ecpair` `verifySchnorr`)
- `#h` tag pubkey tweak (`tweakPublicKey`)
- NIP-04 request decryption (`nostr-tools`)

## Run

```bash
cd compat && npm install --ignore-scripts
npm run typecheck
```

```bash
cargo run -p pls-core --example compat_vectors -- contract.json /tmp/out
npx --prefix compat tsx compat/check.ts contract.json /tmp/out/tweaks.json /tmp/out/request.json <party-nsec>
```
