# Web app compatibility check

The CLI must produce the same bytes as the [pls-bjp](https://github.com/PrivateLawSociety/pls-bjp)
web app, or contracts and signatures will not work across the two. This folder
checks a contract made by the CLI with the web app's own JavaScript libraries,
pinned to the versions pls-bjp uses.

`check.mjs` checks:

- the multisig address, with `pls-bitcoin-lib` (WASM), called as pls-bjp calls it
- the signed digest, with `hashFromJSON` copied from pls-core
- every signature, with `ecpair` `verifySchnorr`
- the `h` tag tweak, with `tweakPublicKey` copied from pls-bjp
- that a request event decrypts with `nostr-tools` NIP-04

## Run it

```bash
cd compat && npm install --ignore-scripts
```

```bash
cargo run -p pls-core --example compat_vectors -- contract.json /tmp/out
```

```bash
node compat/check.mjs contract.json /tmp/out/tweaks.json /tmp/out/request.json <party nsec>
```

The fixed values in `crates/pls-core/tests/web_compat.rs` came from these same
libraries, so `cargo test` catches a break without Node.
