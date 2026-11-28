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
            <a href="#how" className="hidden hover:underline sm:inline">
              How it works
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

          {/* Compact 3-Step Pillars (Zero bloat) */}
          <section id="how" className="scroll-mt-24 pb-16">
            <h2 className="font-display mb-5 text-[clamp(24px,3.4vw,36px)] leading-[1.08] font-extrabold tracking-[-0.03em]">
              How it works.
            </h2>

            <div className="grid grid-cols-1 gap-4 md:grid-cols-3">
              <div className="tactile-box bg-[#cde6ff]! p-5">
                <span className="font-mono-code text-[11.5px] font-extrabold">
                  01 · HUMAN + AI
                </span>
                <h3 className="font-display mt-1.5 mb-1 text-[20px] font-extrabold">
                  Chat in plain words
                </h3>
                <p className="text-[14px] leading-[1.45] text-[#141414]/80">
                  Your AI drafts terms, checks reputation, and asks your yes
                  before moving a cent.
                </p>
              </div>

              <div className="tactile-box bg-[#a8f5cd]! p-5">
                <span className="font-mono-code text-[11.5px] font-extrabold">
                  02 · P2P VAULT
                </span>
                <h3 className="font-display mt-1.5 mb-1 text-[20px] font-extrabold">
                  2-key Bitcoin safe
                </h3>
                <p className="text-[14px] leading-[1.45] text-[#141414]/80">
                  Both sides lock skin in the game directly on-chain. No bank or
                  platform holds custody.
                </p>
              </div>

              <div className="tactile-box bg-[#ffe478]! p-5">
                <span className="font-mono-code text-[11.5px] font-extrabold">
                  03 · CHOSEN REFEREE
                </span>
                <h3 className="font-display mt-1.5 mb-1 text-[20px] font-extrabold">
                  Voluntary justice
                </h3>
                <p className="text-[14px] leading-[1.45] text-[#141414]/80">
                  Pick an arbitrator you both trust. Only steps in if someone
                  breaks the agreement.
                </p>
              </div>
            </div>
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
              href="https://github.com/MiguelMedeiros/pls-agent/blob/dev/skills/pls/SKILL.md"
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
