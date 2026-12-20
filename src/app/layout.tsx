import type { Metadata } from "next";
import { Space_Grotesk, IBM_Plex_Mono, Playfair_Display } from "next/font/google";

import { AppProviders } from "@/components/providers";

import "./globals.css";

const spaceGrotesk = Space_Grotesk({
  variable: "--font-space-grotesk",
  subsets: ["latin"],
});

const plexMono = IBM_Plex_Mono({
  variable: "--font-plex-mono",
  subsets: ["latin"],
  weight: ["400", "500", "700"],
});

const playfairDisplay = Playfair_Display({
  variable: "--font-playfair-display",
  subsets: ["latin"],
  weight: ["400", "700"],
});

export const metadata: Metadata = {
  title: "Blink Bounties",
  description: "Trustless escrow bounties powered by Solana Actions",
};

export default function RootLayout({
  children,
}: Readonly<{
  children: React.ReactNode;
}>) {
  return (
    <html lang="en">
      <body className={`${spaceGrotesk.variable} ${plexMono.variable} ${playfairDisplay.variable} antialiased`}>
        <div
          role="status"
          className="border-b border-[color:var(--olive-200)] bg-[color:var(--olive-100)] px-4 py-1.5 text-center text-xs font-semibold text-[color:var(--olive-700)]"
        >
          Devnet only &mdash; no real money. Tokens on this site have no monetary value.
        </div>
        <AppProviders>{children}</AppProviders>
      </body>
    </html>
  );
}
