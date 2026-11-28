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
  title: "PLS Agent: You Chat. Your AI Protects.",
  description:
    "Make scam-proof deals with humans or AI agents right from chat. Zero middlemen, zero 20% fees, zero tech jargon.",
  icons: { icon: "/favicon.svg" },
  openGraph: {
    title: "PLS Agent: You Chat. Your AI Protects.",
    description:
      "Make deals with strangers without trusting strangers. Built on Private Law Society for humans and AI agents.",
    type: "website",
  },
  twitter: {
    card: "summary_large_image",
    title: "PLS Agent: You Chat. Your AI Protects.",
    description:
      "Make scam-proof deals with humans or AI agents right from chat. 0% middleman fees.",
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
