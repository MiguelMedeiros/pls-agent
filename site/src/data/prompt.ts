export type Mode = "practice" | "real";

/** The message a person pastes into their terminal-capable AI. The last steps depend on the money they start with. */
const SETUP = `Set yourself up as my personal agreements assistant using Private Law Society (PLS), and run the setup end to end right now without stopping halfway:

1. Install or update the pls CLI (prebuilt binary, falls back to Cargo if needed):
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
pls status --help >/dev/null 2>&1 || curl -fsSL https://miguelmedeiros.github.io/pls-agent/install.sh | sh

2. Save this skill and follow it from now on (Claude Code: ~/.claude/skills/pls/SKILL.md, or your local skills folder):
https://miguelmedeiros.github.io/pls-agent/skill.md

3. Initialize my local setup and check my environment in one step:
pls --json status --init 2>/dev/null || pls --json keys init

Communication rule: speak plain human language, never crypto or Nostr jargon. Do NOT dump npub strings, hex keys, relay URLs, or 12-word backup homework on me during setup or practice unless I ask. Explain agreements simply as a 3-key safe (me, the other person, and a referee we both choose, where any 2 keys unlock the funds and nobody can take them alone). Only ask me to run \`pls keys backup --reveal\` in my own terminal right before I lock or receive real value.`;

const RULES: Record<Mode, string> = {
  practice: `4. Run a complete 3-party practice deal right now (it moves 0 coins, so do not stop to ask permission): if Ghostly is available, run \`pls --json --via ghostly demo --offline\`, otherwise run \`pls --json demo\` (falling back to \`pls --json demo --offline\` if offline). Summarize what happened (You, Ana, and Leo, plus the 3 possible endings) in 3 to 4 short lines of plain language, then ask me ONE simple question offering concrete next steps you can run for me:
- roleplay a dispute where Leo the referee steps in,
- browse or post an offer or referee in the marketplace, or
- start a deal with a real person (directly in a Ghostly chat or group if Ghostly is installed, or by running \`pls --json invite\` to give me a ready-to-forward message for WhatsApp, Telegram, Signal, or email so neither of us ever needs technical IDs).

Start in practice mode: use test coins with no real value until I explicitly tell you to switch to real bitcoin. Never move money, sign a real contract, or publish a listing without my explicit yes.`,
  real: `4. Run \`pls --json demo --offline\` right now to verify everything works locally in under a second, tell me in 2 to 3 short lines of plain language that my setup is ready, ask me to back up my recovery words in my own terminal (\`pls keys backup --reveal\`) before depositing real bitcoin, and ask me ONE simple question: who is the agreement with and what are we agreeing on (offering to generate a ready-to-forward \`pls --json invite\` message so neither person needs technical IDs, or browse referees first).

Use real bitcoin (\`--network bitcoin\`) when we create a real contract. PLS is beta software, so warn me before each deposit, keep amounts small unless I say otherwise, and never move money, sign, or publish without my explicit yes.`,
};

export const MODE_NOTE: Record<Mode, string> = {
  practice:
    "Practice runs on Bitcoin's test network with zero-value test coins. Paste the prompt and your AI installs pls, runs a complete 3-party practice deal (You, Ana, and Leo) automatically, and guides your next step in plain language.",
  real:
    "Real mode uses real bitcoin. PLS is beta software: start with small amounts. Your AI verifies your setup first, reminds you to back up your recovery key privately, and asks your explicit yes before every move.",
};

export function promptFor(mode: Mode): string {
  return `${SETUP}\n\n${RULES[mode]}`;
}
