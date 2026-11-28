import type { Metadata } from "next";
import { Bricolage_Grotesque, Inter, JetBrains_Mono } from "next/font/google";
import "./globals.css";

const display = Bricolage_Grotesque({
  subsets: ["latin"],
  weight: ["600", "700", "800"],
  variable: "--font-display",
});

const inter = Inter({
  subsets: ["latin"],
  weight: ["400", "500", "600", "700"],
  variable: "--font-inter",
});

const mono = JetBrains_Mono({
  subsets: ["latin"],
  weight: ["500", "700"],
  variable: "--font-mono",
});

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
    <html
      lang="en"
      className={`${display.variable} ${inter.variable} ${mono.variable}`}
    >
      <body>{children}</body>
    </html>
  );
}
