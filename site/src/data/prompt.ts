export type Mode = "practice" | "real";

/** The message a person pastes into their terminal-capable AI. The last paragraph depends on the money they start with. */
const SETUP = `Set yourself up to make Private Law Society (PLS) contracts for me:

1. Install the pls CLI (prebuilt binary, falls back to Cargo if needed):
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
pls keys --help >/dev/null 2>&1 || curl -fsSL https://miguelmedeiros.github.io/pls-agent/install.sh | sh

2. Save this skill and follow it from now on (Claude Code: ~/.claude/skills/pls/SKILL.md):
https://miguelmedeiros.github.io/pls-agent/skill.md

3. Run \`pls --json keys init\`, show me my npub, and tell me how to back up my words myself.

4. Offer to run \`pls --json demo\` right now so I can see a complete 3-party practice deal (You, Ana, and Leo) work end to end in seconds, then explain my next options.`;

const RULES: Record<Mode, string> = {
  practice:
    "Start in practice mode: use testnet (test coins with no value) until I tell you to switch to real bitcoin. Never move money, sign or publish without my explicit yes.",
  real:
    "Use real bitcoin (mainnet). PLS is beta software, so warn me before each deposit and keep amounts small unless I say otherwise. Never move money, sign or publish without my explicit yes.",
};

export const MODE_NOTE: Record<Mode, string> = {
  practice:
    "Practice runs the same steps on Bitcoin's test network, with coins that have no value. Ask your AI to run a solo practice demo anytime, or tell it when you want to switch to real bitcoin.",
  real:
    "Real mode moves real bitcoin. PLS is beta software: use amounts you can afford to lose. Your AI still asks your yes before every move.",
};

export function promptFor(mode: Mode): string {
  return `${SETUP}\n\n${RULES[mode]}`;
}
