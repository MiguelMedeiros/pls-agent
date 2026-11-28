# Security Policy

## Supported versions

`pls-agent` is currently in **beta** and defaults to `bitcoin_testnet`.

| Version | Supported |
| --- | --- |
| `0.1.x` (`dev` / `main`) | Yes |

## Reporting a vulnerability

**Please do not open public GitHub issues for security vulnerabilities**, especially issues involving:

- Taproot multisig address derivation, PSBT construction, or spend verification
- Key generation, storage (`identity.json`), or secret handling
- Prompt-injection bypasses in `skills/pls/SKILL.md` or `--confirm` safety checks
- Signature verification or Nostr encryption/authentication

Instead, report vulnerabilities privately through **[GitHub Private Vulnerability Reporting](https://github.com/MiguelMedeiros/pls-agent/security/advisories/new)**.

Include clear reproduction steps and affected files or commands. We will acknowledge receipt promptly and coordinate a fix before public disclosure.
