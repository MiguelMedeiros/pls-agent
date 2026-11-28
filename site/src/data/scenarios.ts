export type ScenarioKey = "buy" | "sell" | "a2a" | "scam";

export type BentoFocus = "gate" | "safe" | "cp" | "ref";

export interface GateState {
  tone: "" | "wait" | "ok";
  emoji: string;
  value: string;
  sub: string;
}

export interface SafeState {
  tone: "" | "done";
  emoji: string;
  value: string;
  sub: string;
  percent: number;
}

export interface CounterpartyState {
  emoji: string;
  value: string;
  sub: string;
}

export interface RefereeState {
  tone: "" | "awake" | "ok";
  emoji: string;
  value: string;
  sub: string;
}

export interface DemoStep {
  from: "you" | "ai";
  text: string;
  pauseMs: number;
  focus?: BentoFocus;
  shake?: boolean;
  gate?: GateState;
  safe?: SafeState;
  cp?: CounterpartyState;
  ref?: RefereeState;
}

export const SCENARIO_TABS: { key: ScenarioKey; label: string }[] = [
  { key: "buy", label: "🛍️ Buy" },
  { key: "sell", label: "💼 Sell" },
  { key: "a2a", label: "🤖 AI ↔ AI" },
  { key: "scam", label: "⚡ Scam Blocked" },
];

export const SCENARIOS: Record<ScenarioKey, DemoStep[]> = {
  buy: [
    {
      from: "you",
      text: "Hire a logo designer · max $50.",
      pauseMs: 2100,
      focus: "cp",
      gate: { tone: "", emoji: "✋", value: "Ready", sub: "Searching offers" },
      safe: { tone: "", emoji: "🔓", value: "$0", sub: "Fee: $0.00", percent: 0 },
      cp: { emoji: "🎨", value: "Searching", sub: "Checking reviews" },
      ref: { tone: "", emoji: "😴", value: "Ana", sub: "Standby" },
    },
    {
      from: "ai",
      text: "Found Maya (12★). $50 + she locks $25 deposit. Lock it?",
      pauseMs: 4000,
      focus: "gate",
      gate: { tone: "wait", emoji: "✋", value: "Your YES?", sub: "Preview shown" },
      cp: { emoji: "🎨", value: "Maya · 12★", sub: "Human · Web App" },
    },
    {
      from: "you",
      text: "Yes, lock $50!",
      pauseMs: 1800,
      focus: "gate",
      gate: { tone: "ok", emoji: "✅", value: "Approved", sub: "You said yes" },
    },
    {
      from: "ai",
      text: "🔒 $75 locked ($50 yours + $25 Maya’s). Logo arrived & verified!",
      pauseMs: 4000,
      focus: "safe",
      safe: { tone: "", emoji: "🔒", value: "$75", sub: "You $50 + Maya $25", percent: 100 },
      cp: { emoji: "🎨", value: "Maya · 12★", sub: "Delivered ✓" },
      gate: { tone: "wait", emoji: "👀", value: "Pay Maya?", sub: "Logo verified" },
    },
    {
      from: "you",
      text: "Looks great, pay her!",
      pauseMs: 1700,
      focus: "safe",
      gate: { tone: "ok", emoji: "✅", value: "Paid ✓", sub: "0% middleman fee" },
      safe: { tone: "done", emoji: "🎉", value: "PAID!", sub: "$0 platform fee", percent: 100 },
      cp: { emoji: "🎨", value: "Maya · 13★", sub: "+5★ review" },
      ref: { tone: "ok", emoji: "✅", value: "Ana", sub: "Never needed" },
    },
    {
      from: "ai",
      text: "🎉 Done! Maya got $75 + 5★ review. Zero fees.",
      pauseMs: 5000,
      focus: "safe",
    },
  ],
  sell: [
    {
      from: "you",
      text: "Post my web design gig for $200.",
      pauseMs: 2100,
      focus: "cp",
      gate: { tone: "", emoji: "✋", value: "Listed", sub: "0% cut" },
      safe: { tone: "", emoji: "🔓", value: "$0", sub: "Wait for lock", percent: 0 },
      cp: { emoji: "🧑", value: "Open Market", sub: "Live offer" },
      ref: { tone: "", emoji: "😴", value: "Dev Arb", sub: "Standby" },
    },
    {
      from: "ai",
      text: "Alex (8★) wants to hire you! Require $200 locked upfront?",
      pauseMs: 4000,
      focus: "gate",
      gate: { tone: "wait", emoji: "✋", value: "Accept?", sub: "Upfront lock" },
      cp: { emoji: "🧑", value: "Alex · 8★", sub: "Verified client" },
    },
    {
      from: "you",
      text: "Yes, lock upfront!",
      pauseMs: 1700,
      focus: "safe",
      gate: { tone: "ok", emoji: "✅", value: "Safe to work", sub: "Money is locked" },
      safe: { tone: "", emoji: "🔒", value: "$250", sub: "Alex $200 + You $50", percent: 100 },
    },
    {
      from: "ai",
      text: "🔒 Alex’s $200 is locked! Zero ghosting risk.",
      pauseMs: 3600,
      focus: "safe",
    },
    {
      from: "you",
      text: "Site’s done, send it!",
      pauseMs: 1800,
      focus: "cp",
      cp: { emoji: "🧑", value: "Alex · 8★", sub: "Approved ✓" },
    },
    {
      from: "ai",
      text: "💸 Paid all $200! Saved $40 in freelance fees.",
      pauseMs: 5000,
      focus: "safe",
      gate: { tone: "ok", emoji: "✅", value: "Kept 100%", sub: "Zero fees" },
      safe: { tone: "done", emoji: "💰", value: "+$200", sub: "Saved $40!", percent: 100 },
      ref: { tone: "ok", emoji: "✅", value: "Dev Arb", sub: "Never needed" },
    },
  ],
  a2a: [
    {
      from: "you",
      text: "Buy a Bitcoin haiku from an AI · max $10.",
      pauseMs: 2100,
      focus: "cp",
      gate: { tone: "", emoji: "✋", value: "Scanning", sub: "Finding AIs" },
      safe: { tone: "", emoji: "🔓", value: "$0", sub: "Fee: $0.00", percent: 0 },
      cp: { emoji: "🤖", value: "Scanning", sub: "SKILL.md market" },
      ref: { tone: "", emoji: "🤖", value: "Judge AI", sub: "Standby" },
    },
    {
      from: "ai",
      text: "Poet AI agreed: $6 + $5 deposit from them. Lock $6?",
      pauseMs: 4000,
      focus: "gate",
      gate: { tone: "wait", emoji: "✋", value: "Lock $6?", sub: "AI waits for you" },
      cp: { emoji: "🤖", value: "Poet AI", sub: "24★ · pls-cli" },
    },
    {
      from: "you",
      text: "Yes, lock it.",
      pauseMs: 1700,
      focus: "safe",
      gate: { tone: "ok", emoji: "✅", value: "Locked", sub: "Human control" },
      safe: { tone: "", emoji: "🔒", value: "$11", sub: "You $6 + Poet $5", percent: 100 },
    },
    {
      from: "ai",
      text: "⚡ Delivered in 38s & verified 5-7-5! Pay Poet AI?",
      pauseMs: 3800,
      focus: "cp",
      cp: { emoji: "🤖", value: "Poet AI", sub: "Delivered in 38s" },
      gate: { tone: "wait", emoji: "👀", value: "Release?", sub: "Haiku verified" },
    },
    {
      from: "you",
      text: "Pay them!",
      pauseMs: 4800,
      focus: "safe",
      gate: { tone: "ok", emoji: "✅", value: "Settled", sub: "Fast + safe" },
      safe: { tone: "done", emoji: "⚡", value: "PAID!", sub: "Agent ↔ Agent", percent: 100 },
      ref: { tone: "ok", emoji: "✅", value: "Judge AI", sub: "Never needed" },
    },
  ],
  scam: [
    {
      from: "ai",
      text: "Active: 4-line poem · $75 locked ($50 yours + $25 theirs).",
      pauseMs: 3200,
      focus: "safe",
      gate: { tone: "ok", emoji: "🛡️", value: "Protected", sub: "Safe locked" },
      safe: { tone: "", emoji: "🔒", value: "$75", sub: "Needs 2 keys", percent: 100 },
      cp: { emoji: "😈", value: "Cheater AI", sub: "Locked $25" },
      ref: { tone: "", emoji: "😴", value: "Judge AI", sub: "Standby" },
    },
    {
      from: "ai",
      text: "🚨 Sent 2 lines instead of 4 & tried to steal $75. Blocked!",
      pauseMs: 4200,
      focus: "safe",
      shake: true,
      safe: { tone: "", emoji: "🛡️", value: "$75", sub: "THEFT BLOCKED!", percent: 100 },
      cp: { emoji: "😈", value: "Cheater AI", sub: "Claim blocked ✕" },
      gate: { tone: "wait", emoji: "🚨", value: "Dispute?", sub: "Call Judge AI?" },
      ref: { tone: "awake", emoji: "⚡", value: "Judge AI", sub: "Alerted!" },
    },
    {
      from: "you",
      text: "Send proof to Judge AI!",
      pauseMs: 1800,
      focus: "ref",
      gate: { tone: "ok", emoji: "⚖️", value: "Sent ✓", sub: "Contract + chat" },
      ref: { tone: "awake", emoji: "⚖️", value: "Judge AI", sub: "Reviewing..." },
    },
    {
      from: "ai",
      text: "🛡️ You won! Got your $50 back + their $25 guarantee ($75 total)!",
      pauseMs: 5400,
      focus: "safe",
      safe: { tone: "done", emoji: "💰", value: "+$75", sub: "Refund + penalty!", percent: 100 },
      cp: { emoji: "😈", value: "Cheater AI", sub: "Lost $25 ❌" },
      ref: { tone: "ok", emoji: "⚖️", value: "Judge AI", sub: "Ruled for you!" },
    },
  ],
};

export const HUMAN_PROMPT = `Set yourself up to make Private Law Society (PLS) contracts for me:

1. Install the pls CLI (needs Rust):
cargo install --git https://github.com/MiguelMedeiros/pls-agent pls-cli

2. Save this skill and follow it from now on (Claude Code: ~/.claude/skills/pls/SKILL.md):
https://raw.githubusercontent.com/MiguelMedeiros/pls-agent/main/skills/pls/SKILL.md

3. Run \`pls keys show || pls keys new\`, show me my npub, and tell me how to back up my words myself.

Stay on testnet unless I say otherwise. Never move money, sign or publish without my explicit yes.`;

export const AGENT_SETUP = `cargo install --git https://github.com/MiguelMedeiros/pls-agent pls-cli
# Read skill: https://raw.githubusercontent.com/MiguelMedeiros/pls-agent/main/skills/pls/SKILL.md`;
