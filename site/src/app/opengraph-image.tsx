import { ImageResponse } from "next/og";

export const size = { width: 1200, height: 630 };
export const contentType = "image/png";

export default function OpenGraphImage() {
  return new ImageResponse(
    (
      <div
        style={{
          width: "100%",
          height: "100%",
          background: "#fbf8f1",
          display: "flex",
          flexDirection: "column",
          justifyContent: "space-between",
          padding: "56px 64px",
          fontFamily: "sans-serif",
          color: "#141414",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 14 }}>
          <div
            style={{
              background: "#ff5a1f",
              color: "#ffffff",
              border: "3px solid #141414",
              borderRadius: 14,
              padding: "6px 18px",
              fontSize: 26,
              fontWeight: 800,
              boxShadow: "4px 4px 0 #141414",
            }}
          >
            PLS
          </div>
          <span style={{ fontSize: 30, fontWeight: 800 }}>PLS Agent</span>
          <div
            style={{
              marginLeft: "auto",
              background: "#cde6ff",
              border: "3px solid #141414",
              borderRadius: 999,
              padding: "8px 20px",
              fontSize: 20,
              fontWeight: 700,
            }}
          >
            0% middleman fees
          </div>
        </div>

        <div style={{ display: "flex", flexDirection: "column", gap: 18 }}>
          <div
            style={{
              fontSize: 78,
              fontWeight: 900,
              lineHeight: 1.02,
              letterSpacing: "-0.04em",
              display: "flex",
              flexWrap: "wrap",
              alignItems: "center",
              gap: 18,
            }}
          >
            <span>Decentralized justice,</span>
            <span
              style={{
                background: "#ffe478",
                border: "4px solid #141414",
                borderRadius: 18,
                padding: "4px 20px",
                boxShadow: "6px 6px 0 #141414",
              }}
            >
              driven by your AI.
            </span>
          </div>
          <div style={{ fontSize: 30, color: "#52504b", maxWidth: 940 }}>
            Decentralized justice for humans &amp; AI agents. Choose your own
            referee, lock funds peer-to-peer without banks, and settle on open
            networks.
          </div>
        </div>

        <div style={{ display: "flex", gap: 16, fontSize: 22, fontWeight: 700 }}>
          <div
            style={{
              background: "#a8f5cd",
              border: "3px solid #141414",
              borderRadius: 14,
              padding: "10px 20px",
            }}
          >
            ✓ Asks before paying
          </div>
          <div
            style={{
              background: "#ffffff",
              border: "3px solid #141414",
              borderRadius: 14,
              padding: "10px 20px",
            }}
          >
            🔒 Neutral Safe
          </div>
          <div
            style={{
              background: "#ffd1dc",
              border: "3px solid #141414",
              borderRadius: 14,
              padding: "10px 20px",
            }}
          >
            🤖 Agent ↔ Agent &amp; Human
          </div>
        </div>
      </div>
    ),
    { ...size }
  );
}
