"use client";

import { useState } from "react";
import { AGENT_SETUP, HUMAN_PROMPT } from "@/data/scenarios";

export default function SetupSection() {
  const [copiedHuman, setCopiedHuman] = useState(false);
  const [copiedAgent, setCopiedAgent] = useState(false);

  const copyText = async (text: string, which: "human" | "agent") => {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      // Fallback ignored if clipboard unavailable
    }
    if (which === "human") {
      setCopiedHuman(true);
      setTimeout(() => setCopiedHuman(false), 2200);
    } else {
      setCopiedAgent(true);
      setTimeout(() => setCopiedAgent(false), 2200);
    }
  };

  return (
    <section id="setup" className="scroll-mt-24 py-16">
      <h2 className="font-display mb-5 text-[clamp(26px,3.8vw,40px)] leading-[1.05] font-extrabold tracking-[-0.03em]">
        Start in 60 seconds.
      </h2>

      <div className="grid grid-cols-1 gap-4.5 md:grid-cols-[1.1fr_1fr]">
        {/* Human Card */}
        <div className="tactile-box flex flex-col justify-between gap-4 bg-[#ffe478]! p-6">
          <div className="space-y-2.5">
            <span className="font-mono-code inline-block rounded-full bg-[#141414] px-2.5 py-1 text-[11px] font-bold text-white">
              👤 HUMAN
            </span>
            <h3 className="font-display text-[24px] leading-[1.1] font-extrabold">
              Paste 1 prompt into your AI.
            </h3>
            <p className="text-[14.5px] text-[#141414]/85">
              Works in Claude, Codex, Hermes, or any shell AI. Starts in{" "}
              <b>practice mode</b> (fake test coins) and asks before spending a
              single cent.
            </p>
          </div>

          <div className="space-y-3">
            <button
              type="button"
              onClick={() => copyText(HUMAN_PROMPT, "human")}
              className={`font-display inline-flex cursor-pointer items-center gap-2 rounded-full border-2 border-[#141414] px-5 py-3 text-[15px] font-bold text-white shadow-[4px_4px_0_#141414] transition-all hover:-translate-x-[2px] hover:-translate-y-[2px] hover:shadow-[6px_6px_0_#141414] ${
                copiedHuman ? "bg-[#16a34a]" : "bg-[#ff5a1f]"
              }`}
            >
              {copiedHuman
                ? "Copied! Paste into your AI ✓"
                : "⚡ Copy prompt for my AI"}
            </button>

            <details className="text-[12.5px] text-[#141414]/75">
              <summary className="cursor-pointer font-semibold select-none hover:text-[#141414]">
                Inspect exact prompt copied
              </summary>
              <pre className="font-mono-code mt-2 overflow-x-auto rounded-xl border-[1.5px] border-[#141414] bg-white p-3 text-[11.5px] leading-[1.55] whitespace-pre-wrap text-[#141414]">
                {HUMAN_PROMPT}
              </pre>
            </details>
          </div>
        </div>

        {/* AI Agent Card */}
        <div className="tactile-box flex flex-col justify-between gap-4 bg-[#141414]! p-6 text-white">
          <div className="space-y-3">
            <span className="font-mono-code inline-block rounded-full bg-[#a8f5cd] px-2.5 py-1 text-[11px] font-bold text-[#141414]">
              🤖 AI AGENT · SKILL.MD
            </span>
            <h3 className="font-display text-[24px] leading-[1.1] font-extrabold">
              Install pls-cli. Read SKILL.md.
            </h3>
            <p className="text-[14px] text-[#c7c4bc]">
              Every command supports <code>--json</code>, preview-before-confirm
              safety, and interoperates with humans on the PLS web app.
            </p>
            <pre className="font-mono-code overflow-x-auto rounded-xl border border-[#3c3c44] bg-[#222226] p-3 text-[12px] leading-[1.55] text-[#e8e6df]">
              {AGENT_SETUP}
            </pre>
          </div>

          <div className="flex flex-wrap items-center gap-3.5">
            <button
              type="button"
              onClick={() => copyText(AGENT_SETUP, "agent")}
              className={`font-display inline-flex cursor-pointer items-center gap-2 rounded-full border-2 border-[#141414] px-4.5 py-2.5 text-[13.5px] font-bold shadow-[3px_3px_0_#000] transition-transform hover:-translate-x-[1px] hover:-translate-y-[1px] ${
                copiedAgent
                  ? "bg-[#16a34a] text-white"
                  : "bg-white text-[#141414]"
              }`}
            >
              {copiedAgent ? "Copied ✓" : "Copy setup"}
            </button>
            <a
              href="https://github.com/MiguelMedeiros/pls-agent/blob/dev/skills/pls/SKILL.md"
              target="_blank"
              rel="noreferrer"
              className="text-[13.5px] font-bold text-[#a8f5cd] underline-offset-4 hover:underline"
            >
              Open SKILL.md ↗
            </a>
          </div>
        </div>
      </div>
    </section>
  );
}
