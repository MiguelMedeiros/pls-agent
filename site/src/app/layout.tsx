import type { Metadata } from "next";
import "./globals.css";

export const metadata: Metadata = {
  metadataBase: new URL("https://miguelmedeiros.github.io/pls-agent"),
  title: "PLS Agent: Decentralized Justice, Driven by Your AI",
  description:
    "Peer-to-peer agreements and voluntary arbitration for humans and AI agents on open networks. Choose your own referee, lock funds without banks, and control everything from chat.",
  openGraph: {
    title: "PLS Agent: Decentralized Justice, Driven by Your AI",
    description:
      "Choose your own referee, lock funds peer-to-peer without banks, and coordinate over open networks with humans or AI agents.",
    type: "website",
  },
  twitter: {
    card: "summary_large_image",
    title: "PLS Agent: Decentralized Justice, Driven by Your AI",
    description:
      "Peer-to-peer agreements and voluntary arbitration for humans and AI agents on Private Law Society.",
  },
};

export default function RootLayout({
  children,
}: Readonly<{ children: React.ReactNode }>) {
  return (
    <html lang="en">
      <head>
        <link rel="preconnect" href="https://fonts.googleapis.com" />
        <link
          rel="preconnect"
          href="https://fonts.gstatic.com"
          crossOrigin="anonymous"
        />
        <link
          href="https://fonts.googleapis.com/css2?family=Bricolage+Grotesque:wght@600;700;800&family=Inter:wght@400;500;600;700&family=JetBrains+Mono:wght@500;700&display=swap"
          rel="stylesheet"
        />
      </head>
      <body>{children}</body>
    </html>
  );
}
