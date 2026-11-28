"use client";

import { useEffect, useRef, useState } from "react";
import {
  BentoFocus,
  CounterpartyState,
  DemoStep,
  GateState,
  RefereeState,
  SCENARIOS,
  SCENARIO_TABS,
  SafeState,
  ScenarioKey,
} from "@/data/scenarios";

interface ChatBubble {
  id: number;
  from: "you" | "ai";
  text: string;
}

const DEFAULT_GATE: GateState = {
  tone: "",
  emoji: "✋",
  value: "In control",
  sub: "Asks before paying",
};
const DEFAULT_SAFE: SafeState = {
  tone: "",
  emoji: "🔓",
  value: "$0",
  sub: "Fee: $0.00",
  percent: 0,
};
const DEFAULT_CP: CounterpartyState = {
  emoji: "🎨",
  value: "Searching",
  sub: "Human or AI",
};
const DEFAULT_REF: RefereeState = {
  tone: "",
  emoji: "😴",
  value: "Ana",
  sub: "Standby",
};

export default function LiveDealDemo() {
  const [scenario, setScenario] = useState<ScenarioKey>("buy");
  const [paused, setPaused] = useState(false);
  const [runTrigger, setRunTrigger] = useState({ key: "buy" as ScenarioKey, startAt: 0, nonce: 0 });

  const [messages, setMessages] = useState<ChatBubble[]>([]);
  const [composerText, setComposerText] = useState("");
  const [sendClicked, setSendClicked] = useState(false);
  const [aiThinking, setAiThinking] = useState(false);
  const [stepIdx, setStepIdx] = useState(0);
  const [readProgress, setReadProgress] = useState(0);

  const [gate, setGate] = useState<GateState>(DEFAULT_GATE);
  const [safe, setSafe] = useState<SafeState>(DEFAULT_SAFE);
  const [cp, setCp] = useState<CounterpartyState>(DEFAULT_CP);
  const [referee, setReferee] = useState<RefereeState>(DEFAULT_REF);
  const [focusCard, setFocusCard] = useState<{ card?: BentoFocus; shake?: boolean; tick: number }>({
    tick: 0,
  });

  const pausedRef = useRef(false);
  const feedRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    pausedRef.current = paused;
  }, [paused]);

  useEffect(() => {
    if (feedRef.current) {
      feedRef.current.scrollTop = feedRef.current.scrollHeight;
    }
  }, [messages, aiThinking]);

  useEffect(() => {
    let cancelled = false;
    const steps = SCENARIOS[runTrigger.key];

    const sleepRaw = (ms: number) =>
      new Promise<void>((resolve) => setTimeout(resolve, ms));

    const waitWhilePaused = async () => {
      while (pausedRef.current && !cancelled) {
        await sleepRaw(80);
      }
    };

    const waitCalm = (ms: number) =>
      new Promise<boolean>((resolve) => {
        let elapsed = 0;
        let last = performance.now();
        function frame(now: number) {
          if (cancelled) return resolve(false);
          if (!pausedRef.current) {
            elapsed += now - last;
          }
          last = now;
          const pct = Math.min(100, (elapsed / ms) * 100);
          setReadProgress(pct);
          if (elapsed >= ms) return resolve(true);
          requestAnimationFrame(frame);
        }
        requestAnimationFrame(frame);
      });

    const applyBento = (st: DemoStep, tick: number) => {
      if (st.gate) setGate(st.gate);
      if (st.safe) setSafe(st.safe);
      if (st.cp) setCp(st.cp);
      if (st.ref) setReferee(st.ref);
      setFocusCard({ card: st.focus, shake: st.shake, tick });
    };

    async function run() {
      setMessages([]);
      setComposerText("");
      setSendClicked(false);
      setAiThinking(false);
      setReadProgress(0);
      setFocusCard({ tick: 0 });

      let msgCounter = 1;

      for (let i = 0; i < steps.length; i++) {
        if (cancelled) return;
        const st = steps[i];
        setStepIdx(i);

        // Instant catch-up when user clicked "Next →"
        if (i < runTrigger.startAt) {
          const id = msgCounter++;
          setMessages((prev) => [...prev, { id, from: st.from, text: st.text }]);
          applyBento(st, i + 1);
          continue;
        }

        if (st.from === "you") {
          for (let c = 1; c <= st.text.length; c++) {
            if (cancelled) return;
            await waitWhilePaused();
            if (cancelled) return;
            setComposerText(st.text.slice(0, c));
            await sleepRaw(34);
          }
          await sleepRaw(200);
          if (cancelled) return;
          setSendClicked(true);
          await sleepRaw(140);
          if (cancelled) return;
          setSendClicked(false);
          setComposerText("");

          const id = msgCounter++;
          setMessages((prev) => [...prev, { id, from: "you", text: st.text }]);
          applyBento(st, i + 1);
        } else {
          setAiThinking(true);
          await sleepRaw(620);
          if (cancelled) return;
          await waitWhilePaused();
          if (cancelled) return;
          setAiThinking(false);

          const id = msgCounter++;
          const words = st.text.split(" ");
          setMessages((prev) => [...prev, { id, from: "ai", text: "" }]);

          let acc = "";
          for (let w = 0; w < words.length; w++) {
            if (cancelled) return;
            await waitWhilePaused();
            if (cancelled) return;
            acc += (w ? " " : "") + words[w];
            const snapshot = acc;
            setMessages((prev) =>
              prev.map((m) => (m.id === id ? { ...m, text: snapshot } : m))
            );
            await sleepRaw(55);
          }
          applyBento(st, i + 1);
        }

        const ok = await waitCalm(st.pauseMs);
        if (!ok || cancelled) return;
      }

      if (!cancelled) {
        setRunTrigger((prev) => ({
          key: prev.key,
          startAt: 0,
          nonce: prev.nonce + 1,
        }));
      }
    }

    run();
    return () => {
      cancelled = true;
    };
  }, [runTrigger]);

  const handleSelectScenario = (key: ScenarioKey) => {
    setScenario(key);
    setPaused(false);
    setRunTrigger((prev) => ({ key, startAt: 0, nonce: prev.nonce + 1 }));
  };

  const handleReplay = () => {
    setPaused(false);
    setRunTrigger((prev) => ({ key: scenario, startAt: 0, nonce: prev.nonce + 1 }));
  };

  const handleNext = () => {
    setPaused(false);
    const maxIdx = SCENARIOS[scenario].length - 1;
    const nextIdx = Math.min(stepIdx + 1, maxIdx);
    setRunTrigger((prev) => ({ key: scenario, startAt: nextIdx, nonce: prev.nonce + 1 }));
  };

  const totalSteps = SCENARIOS[scenario].length;

  const focusClass = (card: BentoFocus) => {
    if (focusCard.card !== card) return "";
    return focusCard.shake ? "is-shake" : "is-focus";
  };

  const gateBg =
    gate.tone === "wait"
      ? "bg-[#ffe478]"
      : gate.tone === "ok"
      ? "bg-[#a8f5cd]"
      : "bg-white";

  const refBg =
    referee.tone === "awake"
      ? "bg-[#ffd1dc]"
      : referee.tone === "ok"
      ? "bg-[#a8f5cd]"
      : "bg-white";

  return (
    <div id="demo" className="scroll-mt-24 text-left">
      {/* Top Scenario Pills + Playback Controls */}
      <div className="mb-3.5 flex flex-wrap items-center justify-between gap-2.5">
        <div className="flex flex-wrap gap-2">
          {SCENARIO_TABS.map((t) => {
            const active = scenario === t.key;
            return (
              <button
                key={t.key}
                type="button"
                onClick={() => handleSelectScenario(t.key)}
                className={`cursor-pointer rounded-full border-2 border-[#141414] px-4 py-2 text-[13px] font-bold transition-all ${
                  active
                    ? "translate-x-[2px] translate-y-[2px] bg-[#141414] text-white shadow-none"
                    : "bg-white text-[#141414] shadow-[3px_3px_0_#141414] hover:-translate-x-[1px] hover:-translate-y-[1px]"
                }`}
              >
                {t.label}
              </button>
            );
          })}
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => setPaused((p) => !p)}
            className="font-mono-code cursor-pointer rounded-[10px] border-2 border-[#141414] bg-[#ffe478] px-3 py-1.5 text-[12px] font-bold text-[#141414] shadow-[2px_2px_0_#141414] active:translate-x-[1px] active:translate-y-[1px] active:shadow-none"
          >
            {paused ? "▶ Play" : "⏸ Pause"}
          </button>
          <button
            type="button"
            onClick={handleNext}
            className="font-mono-code cursor-pointer rounded-[10px] border-2 border-[#141414] bg-white px-3 py-1.5 text-[12px] font-bold text-[#141414] shadow-[2px_2px_0_#141414] active:translate-x-[1px] active:translate-y-[1px] active:shadow-none"
          >
            Next →
          </button>
          <button
            type="button"
            onClick={handleReplay}
            aria-label="Replay scenario"
            className="font-mono-code cursor-pointer rounded-[10px] border-2 border-[#141414] bg-white px-3 py-1.5 text-[12px] font-bold text-[#141414] shadow-[2px_2px_0_#141414] active:translate-x-[1px] active:translate-y-[1px] active:shadow-none"
          >
            ↻
          </button>
        </div>
      </div>

      {/* Left Wide Chat + Right 2x2 Minimal Visual Bento */}
      <div className="grid grid-cols-1 items-stretch gap-4.5 lg:grid-cols-[1.2fr_1fr]">
        {/* Left: Chat Window with Real Typewriter */}
        <div className="tactile-box flex min-h-[455px] flex-col overflow-hidden shadow-[6px_6px_0_#141414]">
          <div className="flex items-center justify-between border-b-2 border-[#141414] bg-[#ffe478] px-4 py-3">
            <div className="font-display flex items-center gap-2 text-[15px] font-extrabold">
              <span className="h-2.5 w-2.5 rounded-full border-[1.5px] border-[#141414] bg-[#16a34a]" />
              Chat with Your AI
            </div>
            <span className="font-mono-code rounded-full border-[1.5px] border-[#141414] bg-white px-2.5 py-0.5 text-[11px] font-bold">
              {stepIdx + 1} / {totalSteps}
            </span>
          </div>

          <div className="h-1 w-full bg-[#e8e3d8]">
            <div
              className="h-full bg-[#ff5a1f]"
              style={{ width: `${readProgress}%` }}
            />
          </div>

          <div
            ref={feedRef}
            className="flex max-h-[335px] flex-1 flex-col gap-2.5 overflow-y-auto bg-[#fbf8f1] p-4.5"
          >
            {messages.map((m) => (
              <div
                key={m.id}
                className={`animate-msg max-w-[84%] rounded-[16px] border-2 border-[#141414] px-3.5 py-2.5 text-[14.8px] leading-[1.44] shadow-[3px_3px_0_#141414] ${
                  m.from === "you"
                    ? "self-end rounded-br-[4px] bg-[#ff5a1f] font-medium text-white"
                    : "self-start rounded-bl-[4px] bg-white text-[#141414]"
                }`}
              >
                {m.text}
              </div>
            ))}

            {aiThinking && (
              <div className="inline-flex items-center gap-1.5 self-start rounded-full border-2 border-[#141414] bg-white px-3.5 py-2.5 shadow-[2px_2px_0_#141414]">
                <i className="typing-dot block" />
                <i className="typing-dot block" />
                <i className="typing-dot block" />
              </div>
            )}
          </div>

          {/* Animated Real Composer */}
          <div className="flex items-center gap-2.5 border-t-2 border-[#141414] bg-white px-3.5 py-2.5">
            <div
              className={`flex min-h-[38px] flex-1 items-center rounded-[12px] border-2 border-[#141414] bg-[#fbf8f1] px-3 py-1.5 text-[14px] ${
                composerText ? "text-[#141414]" : "text-[#8c887f]"
              }`}
            >
              {composerText ? (
                <>
                  <span>{composerText}</span>
                  <span className="animate-caret ml-0.5 inline-block h-[15px] w-[2px] bg-[#ff5a1f]" />
                </>
              ) : (
                "Type a message..."
              )}
            </div>
            <div
              className={`font-display rounded-[11px] border-2 border-[#141414] bg-[#ff5a1f] px-3.5 py-2 text-[13px] font-bold text-white shadow-[2px_2px_0_#141414] transition-transform ${
                sendClicked ? "translate-x-[2px] translate-y-[2px] scale-90 shadow-none" : ""
              }`}
            >
              Send
            </div>
          </div>
        </div>

        {/* Right: 2x2 Minimal Visual Bento */}
        <div className="grid grid-cols-2 gap-3.5">
          {/* 1. Approval Gate */}
          <div
            className={`bento-card flex flex-col justify-between p-4.5 ${gateBg} ${focusClass("gate")}`}
          >
            <div className="font-mono-code text-[10.5px] font-bold tracking-[0.08em] text-[#5a5751] uppercase">
              Your Approval
            </div>
            <div>
              <span className="bento-emoji my-2 block text-[32px] leading-none">
                {gate.emoji}
              </span>
              <div className="font-display text-[23px] leading-[1.05] font-extrabold tracking-[-0.02em]">
                {gate.value}
              </div>
              <div className="mt-1 text-[12.5px] font-semibold text-[#5a5751]">
                {gate.sub}
              </div>
            </div>
          </div>

          {/* 2. Neutral Safe */}
          <div
            className={`bento-card flex flex-col justify-between bg-[#141414] p-4.5 text-white ${focusClass("safe")}`}
          >
            <div className="font-mono-code text-[10.5px] font-bold tracking-[0.08em] text-[#a8a59e] uppercase">
              Neutral Safe
            </div>
            <div>
              <span className="bento-emoji my-2 block text-[32px] leading-none">
                {safe.emoji}
              </span>
              <div
                className={`font-display text-[30px] leading-[1.05] font-extrabold tracking-[-0.02em] ${
                  safe.tone === "done" ? "text-[#a8f5cd]" : "text-[#ffe478]"
                }`}
              >
                {safe.value}
              </div>
              <div className="mt-1 text-[12.5px] font-semibold text-[#c7c4bc]">
                {safe.sub}
              </div>
              <div className="mt-2.5 h-2.5 overflow-hidden rounded-full bg-white/15">
                <div
                  className={`bar-fill h-full ${
                    safe.tone === "done" ? "bg-[#a8f5cd]" : "bg-[#ffe478]"
                  }`}
                  style={{ width: `${safe.percent}%` }}
                />
              </div>
            </div>
          </div>

          {/* 3. Counterparty */}
          <div
            className={`bento-card flex flex-col justify-between bg-white p-4.5 ${focusClass("cp")}`}
          >
            <div className="font-mono-code text-[10.5px] font-bold tracking-[0.08em] text-[#5a5751] uppercase">
              Counterparty
            </div>
            <div>
              <span className="bento-emoji my-2 block text-[32px] leading-none">
                {cp.emoji}
              </span>
              <div className="font-display text-[22px] leading-[1.05] font-extrabold tracking-[-0.02em]">
                {cp.value}
              </div>
              <div className="mt-1 text-[12.5px] font-semibold text-[#5a5751]">
                {cp.sub}
              </div>
            </div>
          </div>

          {/* 4. Chosen Referee */}
          <div
            className={`bento-card flex flex-col justify-between p-4.5 ${refBg} ${focusClass("ref")}`}
          >
            <div className="font-mono-code text-[10.5px] font-bold tracking-[0.08em] text-[#5a5751] uppercase">
              Chosen Referee
            </div>
            <div>
              <span className="bento-emoji my-2 block text-[32px] leading-none">
                {referee.emoji}
              </span>
              <div className="font-display text-[23px] leading-[1.05] font-extrabold tracking-[-0.02em]">
                {referee.value}
              </div>
              <div className="mt-1 text-[12.5px] font-semibold text-[#5a5751]">
                {referee.sub}
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
