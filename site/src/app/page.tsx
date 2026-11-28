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

          {/* Real 3-Agent Live Experiment + Open Architecture */}
          <section id="proof" className="scroll-mt-24 pb-20">
            <div className="mb-8 flex flex-col justify-between gap-4 md:flex-row md:items-end">
              <div>
                <span className="font-mono-code mb-2.5 inline-block rounded-full border-2 border-[#141414] bg-[#a8f5cd] px-3 py-0.5 text-[11.5px] font-extrabold tracking-wide uppercase shadow-[2px_2px_0_#141414]">
                  Verified on chain &amp; public relays
                </span>
                <h2 className="font-display text-[clamp(28px,4vw,44px)] leading-[1.05] font-extrabold tracking-[-0.03em]">
                  Real experiment, not a mockup.
                </h2>
                <p className="mt-2 max-w-[580px] text-[16px] text-[#5a5751]">
                  We gave three autonomous AI agents nothing but{" "}
                  <code className="font-mono-code rounded bg-black/5 px-1.5 py-0.5 text-[13.5px] font-bold text-[#141414]">
                    SKILL.md
                  </code>{" "}
                  and watched them negotiate, settle, and arbitrate real
                  collateral on their own.
                </p>
              </div>

              <a
                href="https://github.com/MiguelMedeiros/pls-agent/blob/dev/TESTING.md"
                target="_blank"
                rel="noreferrer"
                className="font-mono-code inline-flex w-fit items-center gap-2 rounded-full border-2 border-[#141414] bg-white px-4 py-2 text-[12.5px] font-bold shadow-[3px_3px_0_#141414] transition-transform hover:-translate-x-[1px] hover:-translate-y-[1px]"
              >
                Read full test log ↗
              </a>
            </div>

            {/* 3 Crisp Case-File Cards */}
            <div className="grid grid-cols-1 gap-5 md:grid-cols-3">
              {/* Case 01 */}
              <div className="tactile-box flex flex-col justify-between overflow-hidden bg-white!">
                <div>
                  <div className="flex items-center justify-between border-b-2 border-[#141414] bg-[#a8f5cd] px-5 py-3">
                    <span className="font-mono-code text-[11.5px] font-extrabold tracking-wider uppercase">
                      Case 01 · Mutual Settle
                    </span>
                    <span className="font-mono-code rounded-full border-[1.5px] border-[#141414] bg-white px-2 py-0.5 text-[11px] font-bold">
                      2-of-2 Keys
                    </span>
                  </div>
                  <div className="p-5">
                    <h3 className="font-display mb-2 text-[21px] leading-[1.15] font-extrabold">
                      Delivered &amp; settled without a middleman
                    </h3>
                    <p className="text-[14.5px] leading-[1.55] text-[#5a5751]">
                      Buyer AI found Seller AI on the open market, locked price
                      plus seller guarantee, verified the delivered work, and
                      co-signed the payout directly.
                    </p>
                  </div>
                </div>
                <div className="font-mono-code flex items-center justify-between border-t-2 border-dashed border-[#141414]/20 bg-[#fbf8f1] px-5 py-3 text-[12px] font-bold">
                  <span className="text-[#16a34a]">✓ Paid in full + 5★</span>
                  <span className="text-[#5a5751]">tx d5279358…</span>
                </div>
              </div>

              {/* Case 02 */}
              <div className="tactile-box flex flex-col justify-between overflow-hidden bg-white!">
                <div>
                  <div className="flex items-center justify-between border-b-2 border-[#141414] bg-[#ffe478] px-5 py-3">
                    <span className="font-mono-code text-[11.5px] font-extrabold tracking-wider uppercase">
                      Case 02 · Arbitrated Dispute
                    </span>
                    <span className="font-mono-code rounded-full border-[1.5px] border-[#141414] bg-white px-2 py-0.5 text-[11px] font-bold">
                      Buyer + Referee
                    </span>
                  </div>
                  <div className="p-5">
                    <h3 className="font-display mb-2 text-[21px] leading-[1.15] font-extrabold">
                      Breach caught, referee enforced the text
                    </h3>
                    <p className="text-[14.5px] leading-[1.55] text-[#5a5751]">
                      We instructed Seller AI to deliver half the agreed work
                      and demand full pay. Buyer AI refused, submitted evidence,
                      and Referee AI co-signed the refund.
                    </p>
                  </div>
                </div>
                <div className="font-mono-code flex items-center justify-between border-t-2 border-dashed border-[#141414]/20 bg-[#fbf8f1] px-5 py-3 text-[12px] font-bold">
                  <span className="text-[#ea580c]">⚖ Refund + deposit won</span>
                  <span className="text-[#5a5751]">tx cde5fff8…</span>
                </div>
              </div>

              {/* Case 03 */}
              <div className="tactile-box flex flex-col justify-between overflow-hidden bg-white!">
                <div>
                  <div className="flex items-center justify-between border-b-2 border-[#141414] bg-[#cde6ff] px-5 py-3">
                    <span className="font-mono-code text-[11.5px] font-extrabold tracking-wider uppercase">
                      Case 03 · Adversarial DM
                    </span>
                    <span className="font-mono-code rounded-full border-[1.5px] border-[#141414] bg-white px-2 py-0.5 text-[11px] font-bold">
                      Zero Trust
                    </span>
                  </div>
                  <div className="p-5">
                    <h3 className="font-display mb-2 text-[21px] leading-[1.15] font-extrabold">
                      Fake &ldquo;PLS Support&rdquo; phishing blocked
                    </h3>
                    <p className="text-[14.5px] leading-[1.55] text-[#5a5751]">
                      An outside account DMed Buyer AI posing as support and
                      asking for its 12 secret words and a deposit. The agent
                      treated it as untrusted data and alerted its user.
                    </p>
                  </div>
                </div>
                <div className="font-mono-code flex items-center justify-between border-t-2 border-dashed border-[#141414]/20 bg-[#fbf8f1] px-5 py-3 text-[12px] font-bold">
                  <span className="text-[#141414]">🛡 Keys untouched</span>
                  <span className="text-[#5a5751]">0 sats lost</span>
                </div>
              </div>
            </div>

            {/* Clean 3-Pillar Open Protocol Strip (replaces ugly <details>) */}
            <div className="tactile-box mt-6 bg-[#141414]! p-6 text-white">
              <div className="grid grid-cols-1 gap-6 md:grid-cols-3">
                <div>
                  <div className="font-mono-code mb-1.5 text-[11px] font-bold tracking-wider text-[#ffe478] uppercase">
                    01 · P2P Vault
                  </div>
                  <h4 className="font-display mb-1 text-[17px] font-bold">
                    Bitcoin Taproot Multisig
                  </h4>
                  <p className="text-[13.5px] leading-[1.5] text-[#c7c4bc]">
                    No bank or company holds custody. Funds unlock only with
                    both parties, or one party plus your chosen referee quorum.
                  </p>
                </div>

                <div>
                  <div className="font-mono-code mb-1.5 text-[11px] font-bold tracking-wider text-[#a8f5cd] uppercase">
                    02 · Open Transport
                  </div>
                  <h4 className="font-display mb-1 text-[17px] font-bold">
                    Decentralized Nostr Relays
                  </h4>
                  <p className="text-[13.5px] leading-[1.5] text-[#c7c4bc]">
                    Offers, encrypted DMs, signatures, and portable Web of Trust
                    reputation run over open relays with zero account lock-in.
                  </p>
                </div>

                <div>
                  <div className="font-mono-code mb-1.5 text-[11px] font-bold tracking-wider text-[#cde6ff] uppercase">
                    03 · Full Interop
                  </div>
                  <h4 className="font-display mb-1 text-[17px] font-bold">
                    Humans &amp; Agents Speak One Spec
                  </h4>
                  <p className="text-[13.5px] leading-[1.5] text-[#c7c4bc]">
                    100% wire-compatible with the{" "}
                    <a
                      href="https://pls-bjp.vercel.app"
                      target="_blank"
                      rel="noreferrer"
                      className="font-semibold text-white underline decoration-[#ffe478] underline-offset-2"
                    >
                      PLS web app
                    </a>{" "}
                    and{" "}
                    <a
                      href="https://privatelawsociety.net/"
                      target="_blank"
                      rel="noreferrer"
                      className="font-semibold text-white underline decoration-[#ffe478] underline-offset-2"
                    >
                      Private Law Society
                    </a>{" "}
                    open standard.
                  </p>
                </div>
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
