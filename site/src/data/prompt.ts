export type Mode = "practice" | "real";

/** The message a person pastes into their AI. The last paragraph depends on the money they start with. */
const SETUP = `Set yourself up to make Private Law Society (PLS) contracts for me:

1. Install the pls CLI (needs Rust):
cargo install --git https://github.com/MiguelMedeiros/pls-agent pls-cli

2. Save this skill and follow it from now on (Claude Code: ~/.claude/skills/pls/SKILL.md):
https://raw.githubusercontent.com/MiguelMedeiros/pls-agent/main/skills/pls/SKILL.md

3. Run \`pls keys show || pls keys new\`, show me my npub, and tell me how to back up my words myself.`;

const RULES: Record<Mode, string> = {
  practice:
    "Start in practice mode: use testnet (test coins with no value) until I tell you to switch to real bitcoin. Never move money, sign or publish without my explicit yes.",
  real:
    "Use real bitcoin (mainnet). PLS is beta software, so warn me before each deposit and keep amounts small unless I say otherwise. Never move money, sign or publish without my explicit yes.",
};

export const MODE_NOTE: Record<Mode, string> = {
  practice:
    "Practice runs the same steps on Bitcoin's test network, with coins that have no value. Tell your AI when you want to switch to real bitcoin.",
  real:
    "Real mode moves real bitcoin. PLS is beta software: use amounts you can afford to lose. Your AI still asks your yes before every move.",
};

export function promptFor(mode: Mode): string {
  return `${SETUP}\n\n${RULES[mode]}`;
}
