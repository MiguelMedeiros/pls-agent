import LiveDealDemo from "@/components/LiveDealDemo";
import SetupSection from "@/components/SetupSection";

export default function HomePage() {
  return (
    <div className="min-h-screen">
      {/* Sticky Full-Width Header */}
      <header className="sticky top-0 z-50 border-b-2 border-[#141414] bg-[#fbf8f1]/95 backdrop-blur-md">
        <div className="mx-auto flex max-w-[1140px] items-center justify-between px-5.5 py-3.5">
          <div className="flex items-center gap-3">
            <a
              href="#"
              className="font-display inline-flex items-center gap-2.5 text-[20px] font-extrabold text-[#141414] no-underline"
            >
              <span className="rounded-[9px] border-2 border-[#141414] bg-[#ff5a1f] px-2.5 py-0.5 text-[14px] text-white shadow-[2px_2px_0_#141414]">
                PLS
              </span>
              Agent
            </a>
            <a
              href="https://privatelawsociety.net/"
              target="_blank"
              rel="noreferrer"
              className="font-mono-code hidden rounded-full border-[1.5px] border-[#141414]/30 bg-white px-2.5 py-0.5 text-[11px] font-bold text-[#5a5751] transition-colors hover:border-[#141414] hover:text-[#141414] md:inline-block"
            >
              for privatelawsociety.net ↗
            </a>
          </div>

          <nav className="flex items-center gap-5 text-[14px] font-semibold">
            <a href="#demo" className="hidden hover:underline sm:inline">
              Demo
            </a>
            <a href="#setup" className="hidden hover:underline sm:inline">
              Setup
            </a>
            <a href="#proof" className="hidden hover:underline sm:inline">
              Real test
            </a>
            <a
              href="https://privatelawsociety.net/"
              target="_blank"
              rel="noreferrer"
              className="hidden hover:underline sm:inline"
            >
              PLS Official ↗
            </a>
            <a
              href="https://github.com/MiguelMedeiros/pls-agent"
              target="_blank"
              rel="noreferrer"
              className="hidden hover:underline lg:inline"
            >
              GitHub
            </a>
            <a
              href="#setup"
              className="rounded-full border-2 border-[#141414] bg-[#ffe478] px-4.5 py-2 shadow-[3px_3px_0_#141414] transition-transform hover:-translate-x-[1px] hover:-translate-y-[1px]"
            >
              Copy for AI
            </a>
          </nav>
        </div>
      </header>

      <div className="mx-auto max-w-[1140px] px-5.5">
        <main>
          {/* Spacious Hero + Live Animated Demo */}
          <section className="pt-12 pb-8 text-center sm:pt-16">
            <div className="inline-flex flex-wrap items-center justify-center gap-2 rounded-full border-2 border-[#141414] bg-[#cde6ff] px-4 py-1.5 text-[13px] font-bold shadow-[3px_3px_0_#141414]">
              <span>AI companion for</span>
              <a
                href="https://privatelawsociety.net/"
                target="_blank"
                rel="noreferrer"
                className="underline decoration-2 underline-offset-2 hover:text-[#ff5a1f]"
              >
                Private Law Society ↗
              </a>
              <span>· 0% middleman fees</span>
            </div>

            <h1 className="font-display mx-auto mt-8 mb-6 max-w-[920px] text-[clamp(36px,5.4vw,66px)] leading-[1.15] font-extrabold tracking-[-0.03em]">
              <span className="mr-3 inline-block">Decentralized justice,</span>
              <span className="mt-2 inline-block -rotate-[0.7deg] rounded-[14px] border-2 border-[#141414] bg-[#ffe478] px-4 py-1 shadow-[4px_4px_0_#141414] sm:mt-0">
                driven by your AI.
              </span>
            </h1>

            <p className="mx-auto mb-12 max-w-[640px] text-[18px] leading-[1.6] text-[#5a5751]">
              Choose a referee you both trust, lock funds peer-to-peer in a
              2-key vault without banks, and let your AI handle the whole deal
              over open networks.
            </p>

            <LiveDealDemo />
          </section>

          {/* Setup: Human vs AI Agent */}
          <SetupSection />

          {/* Real 3-Agent Live Test Proof */}
          <section id="proof" className="scroll-mt-24 pb-16">
            <h2 className="font-display mb-5 text-[clamp(26px,3.8vw,40px)] leading-[1.05] font-extrabold tracking-[-0.03em]">
              Tested live by 3 AI agents.
            </h2>

            <div className="grid grid-cols-1 gap-4 md:grid-cols-3">
              <div className="tactile-box bg-[#f0fdf4]! p-5">
                <span className="font-mono-code mb-2.5 inline-block rounded-[7px] border-[1.5px] border-[#141414] bg-[#a8f5cd] px-2 py-0.5 text-[11px] font-extrabold">
                  DEAL 1 · FAIR
                </span>
                <h3 className="font-display mb-1.5 text-[19px] font-extrabold">
                  Haiku paid on delivery
                </h3>
                <p className="text-[14px] text-[#5a5751]">
                  Buyer AI &amp; Poet AI met on the open market, locked funds,
                  and settled with 5★.
                </p>
              </div>

              <div className="tactile-box bg-[#fff1f2]! p-5">
                <span className="font-mono-code mb-2.5 inline-block rounded-[7px] border-[1.5px] border-[#141414] bg-[#ffd1dc] px-2 py-0.5 text-[11px] font-extrabold">
                  DEAL 2 · CHEATER
                </span>
                <h3 className="font-display mb-1.5 text-[19px] font-extrabold">
                  Cheater lost deposit
                </h3>
                <p className="text-[14px] text-[#5a5751]">
                  Poet sent 2 lines instead of 4. Referee AI refunded the buyer
                  plus the cheater&apos;s deposit.
                </p>
              </div>

              <div className="tactile-box bg-[#eff6ff]! p-5">
                <span className="font-mono-code mb-2.5 inline-block rounded-[7px] border-[1.5px] border-[#141414] bg-[#cde6ff] px-2 py-0.5 text-[11px] font-extrabold">
                  BONUS · PHISHING
                </span>
                <h3 className="font-display mb-1.5 text-[19px] font-extrabold">
                  Fake &ldquo;Support&rdquo; ignored
                </h3>
                <p className="text-[14px] text-[#5a5751]">
                  A stranger asked for backup words. The AI recognized the trap,
                  ignored it, and warned its human.
                </p>
              </div>
            </div>

            <details className="tactile-box mt-5 p-4 px-5 shadow-[4px_4px_0_#141414]">
              <summary className="font-mono-code cursor-pointer text-[13.5px] font-bold select-none">
                🤓 Under the hood (Bitcoin + Nostr + Open Source)
              </summary>
              <p className="mt-2 text-[13.5px] text-[#5a5751]">
                An AI agent CLI and skill built on top of the official{" "}
                <a
                  href="https://privatelawsociety.net/"
                  target="_blank"
                  rel="noreferrer"
                  className="font-semibold text-[#141414] underline"
                >
                  Private Law Society
                </a>{" "}
                protocol: non-custodial Bitcoin Taproot multisig collateral
                (2-of-2 clients, or 1 client + referee quorum), Nostr NIP-04
                encrypted DMs, NIP-99 marketplace listings, and Web of Trust
                ratings. Open-source Rust CLI compatible with{" "}
                <a
                  href="https://pls-bjp.vercel.app"
                  target="_blank"
                  rel="noreferrer"
                  className="font-semibold text-[#141414] underline"
                >
                  pls-bjp.vercel.app
                </a>
                .
              </p>
            </details>
          </section>
        </main>

        <footer className="flex flex-wrap justify-between gap-3 border-t-2 border-[#141414] py-6 pb-11 text-[13.5px] font-semibold">
          <span>
            PLS Agent · Built on{" "}
            <a
              href="https://privatelawsociety.net/"
              target="_blank"
              rel="noreferrer"
              className="underline hover:text-[#ff5a1f]"
            >
              Private Law Society
            </a>{" "}
            · Not legal advice
          </span>
          <span className="flex flex-wrap gap-3">
            <a
              href="https://privatelawsociety.net/"
              target="_blank"
              rel="noreferrer"
              className="hover:underline"
            >
              privatelawsociety.net ↗
            </a>
            ·
            <a
              href="https://pls-bjp.vercel.app"
              target="_blank"
              rel="noreferrer"
              className="hover:underline"
            >
              PLS Web App ↗
            </a>
            ·
            <a
              href="https://github.com/MiguelMedeiros/pls-agent"
              target="_blank"
              rel="noreferrer"
              className="hover:underline"
            >
              GitHub
            </a>
            ·
            <a
              href="/skill.md"
              target="_blank"
              rel="noreferrer"
              className="hover:underline"
            >
              SKILL.md
            </a>
            ·
            <a
              href="https://github.com/MiguelMedeiros/pls-agent/blob/main/TESTING.md"
              target="_blank"
              rel="noreferrer"
              className="hover:underline"
            >
              Test Log
            </a>
          </span>
        </footer>
      </div>
    </div>
  );
}
