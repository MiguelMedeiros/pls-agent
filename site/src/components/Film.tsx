"use client";

import { useEffect, useRef, useState } from "react";
import { MODE_NOTE, Mode, promptFor } from "@/data/prompt";
import { initFilm } from "@/film/engine";

const PLS = "https://privatelawsociety.net/";
const WEB_APP = "https://pls-bjp.vercel.app";
const REPO = "https://github.com/MiguelMedeiros/pls-agent";

/**
 * The whole home page: a pinned film that scroll scrubs, then the prompt.
 * This component owns the markup and the prompt; `film/engine.js` draws and animates the two SVGs.
 */
export default function Film() {
  const [mode, setMode] = useState<Mode>("practice");
  const [copyLabel, setCopyLabel] = useState("Copy prompt for my AI");
  const film = useRef<{ cheer: () => void; destroy: () => void } | null>(null);
  const details = useRef<HTMLDetailsElement>(null);
  const pre = useRef<HTMLPreElement>(null);
  const prompt = promptFor(mode);

  useEffect(() => {
    film.current = initFilm();
    return () => {
      film.current?.destroy();
      film.current = null;
    };
  }, []);

  const pick = (next: Mode) => {
    setMode(next);
    setCopyLabel("Copy prompt for my AI");
  };

  /** Where the clipboard is refused, open the prompt and select it so one keystroke copies it. */
  const selectPrompt = () => {
    if (details.current) details.current.open = true;
    const node = pre.current;
    const selection = window.getSelection();
    if (node && selection) {
      const range = document.createRange();
      range.selectNodeContents(node);
      selection.removeAllRanges();
      selection.addRange(range);
    }
    setCopyLabel("Prompt selected: copy it");
  };

  const copy = () => {
    film.current?.cheer();
    try {
      navigator.clipboard.writeText(prompt).then(
        () => setCopyLabel("Copied. Paste it into your AI"),
        selectPrompt,
      );
    } catch {
      selectPrompt();
    }
  };

  return (
    <>
      <header className="top gut" id="top">
        <div className="brand">
          <a className="home" href="#film">
            <i>PLS</i>Agent
          </a>
          <a className="for" href={PLS} target="_blank" rel="noreferrer">
            for privatelawsociety.net ↗
          </a>
        </div>
        <nav className="menu" aria-label="Main">
          <a className="hide" href="#film">
            How it works
          </a>
          <a className="hide" href={WEB_APP} target="_blank" rel="noreferrer">
            PLS web app ↗
          </a>
          <a className="hide" href={REPO} target="_blank" rel="noreferrer">
            GitHub ↗
          </a>
          <a className="go" href="#start">
            Get prompt
          </a>
        </nav>
        <div className="progress" aria-hidden="true">
          <i id="pageProg" />
        </div>
      </header>

      <section className="film" id="film">
        <div className="stage" id="stage">
          <div className="head gut" id="head">
            <h1>
              Decentralized justice, <em>driven by your AI.</em>
            </h1>
            <p>Two strangers lock money in one safe. It opens only when 2 of 3 agree.</p>
          </div>

          <aside className="scn" id="scn" aria-hidden="true">
            <span className="scn-step" id="scnStep" />
            <b id="scnTitle" />
            <span className="scn-keys">
              <small>Keys that turn</small>
              <i data-k="you">You</i>
              <i data-k="leo">Leo</i>
              <i data-k="ana">Ana</i>
            </span>
            <span className="scn-money" id="scnMoney" />
          </aside>

          <div className="scene">
            <svg
              id="svg"
              viewBox="-600 -290 1200 500"
              preserveAspectRatio="xMidYMid meet"
              role="img"
              aria-label="A short film: you and Ana drop coins into a shared safe and three keys go in. Then three endings: two keys turn and Ana is paid; Ana vanishes and you and the referee Leo open the safe; you disagree and Leo's key decides the split."
            />
          </div>

          <div className="caps gut">
            <div className="cap first" id="cap0">
              <div className="row">
                <a className="btn" href="#start">
                  Get the prompt
                </a>
                <span className="cue">
                  Scroll: watch a deal happen <b>↓</b>
                </span>
              </div>
            </div>
            <div className="cap" id="cap1">
              <span className="tag">The deal</span>
              <h2>Both lock money.</h2>
              <p>You the price. Ana a deposit.</p>
            </div>
            <div className="cap" id="cap2">
              <span className="tag">The rule</span>
              <h2>One safe, three keys.</h2>
              <p>Any two open it. Nobody opens it alone.</p>
            </div>
            <div className="cap" id="cap3">
              <span className="tag">Ending 1 · All good</span>
              <h2>Two keys turn. Ana is paid.</h2>
              <p>The referee never woke up.</p>
            </div>
            <div className="cap" id="cap4">
              <span className="tag">Ending 2 · What if Ana vanishes?</span>
              <h2>You and Leo open it.</h2>
              <p>You get everything back.</p>
            </div>
            <div className="cap" id="cap5">
              <span className="tag">Ending 3 · What if you disagree?</span>
              <h2>Leo&apos;s key decides.</h2>
              <p>He splits it by what the contract says.</p>
            </div>
          </div>
        </div>
      </section>

      <section className="end gut" id="start">
        <h2>Your AI does the rest.</h2>
        <p className="lede">
          Paste one prompt into a terminal-capable AI assistant. It asks your yes before every move:
        </p>
        <div className="agents" aria-label="Compatible AI assistants">
          <div className="agent-pills">
            <span>Claude Code</span>
            <span>Codex</span>
            <span>Cursor</span>
            <span>Windsurf</span>
            <span>Hermes</span>
          </div>
          <p className="agent-note">
            Needs local terminal access to run the <code>pls</code> CLI (plain browser chats like ChatGPT web or Claude.ai web cannot run terminal commands on your machine).
          </p>
        </div>
        <div className="mode" role="group" aria-label="Which money to start with">
          <button type="button" className="practice" aria-pressed={mode === "practice"} onClick={() => pick("practice")}>
            <svg className="coin" viewBox="0 0 44 44" aria-hidden="true">
              <circle cx="22" cy="22" r="18" fill="none" stroke="currentColor" strokeWidth="3" strokeDasharray="5 5" />
              <text x="22" y="28.5" textAnchor="middle">t</text>
            </svg>
            <span>
              <em>Testnet</em>
              <b>Practice</b>
              <small>Test coins, worth nothing</small>
            </span>
          </button>
          <button type="button" className="real" aria-pressed={mode === "real"} onClick={() => pick("real")}>
            <svg className="coin" viewBox="0 0 44 44" aria-hidden="true">
              <circle cx="22" cy="22" r="19" fill="currentColor" />
              <text x="22" y="29" textAnchor="middle">₿</text>
            </svg>
            <span>
              <em>Mainnet</em>
              <b>Real bitcoin</b>
              <small>Real money. Beta: start small</small>
            </span>
          </button>
        </div>
        <p className={`modenote ${mode}`}>{MODE_NOTE[mode]}</p>
        <button className="btn" type="button" onClick={copy}>
          {copyLabel}
        </button>
        <p className="solohint">
          Testing by yourself? Just tell your AI <b>&ldquo;run a practice demo&rdquo;</b> and it plays out You, Ana, and Leo in seconds.
        </p>
        <details ref={details}>
          <summary>See the prompt</summary>
          <pre ref={pre}>{prompt}</pre>
        </details>
      </section>

      <div className="ledge">
        <svg
          id="svg2"
          viewBox="-500 -300 1000 300"
          role="img"
          aria-label="You, Leo and Ana, very large, peek over the footer. Leo is asleep."
        />
      </div>

      <footer className="foot gut">
        <p>
          PLS Agent · Built on{" "}
          <a href={PLS} target="_blank" rel="noreferrer">
            Private Law Society
          </a>{" "}
          · Beta · Not legal advice
        </p>
        <span>
          <a href={`${REPO}/blob/dev/TESTING.md`} target="_blank" rel="noreferrer">
            Test log
          </a>
          <a href={`${REPO}/blob/dev/skills/pls/SKILL.md`} target="_blank" rel="noreferrer">
            SKILL.md
          </a>
          <a href={WEB_APP} target="_blank" rel="noreferrer">
            PLS web app
          </a>
          <a href={REPO} target="_blank" rel="noreferrer">
            GitHub
          </a>
        </span>
      </footer>
    </>
  );
}
