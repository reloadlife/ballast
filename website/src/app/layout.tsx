import type { Metadata } from "next";
import localFont from "next/font/local";
const inter = localFont({
  src: "../../node_modules/@fontsource-variable/inter/files/inter-latin-wght-normal.woff2",
  variable: "--font-inter",
  display: "swap",
  weight: "100 900",
  adjustFontFallback: "Arial",
});
const barlow = localFont({
  src: "../../node_modules/@fontsource/barlow-condensed/files/barlow-condensed-latin-700-normal.woff2",
  variable: "--font-barlow",
  display: "swap",
  weight: "700",
  adjustFontFallback: false,
});
import "./globals.css";
import { Header } from "@/components/header";
import { Footer } from "@/components/footer";
import { absolute, asset, description, siteUrl } from "@/lib/site";
export const metadata: Metadata = {
  metadataBase: new URL(`${siteUrl}/`),
  title: {
    default: "Ballast: free, open-source disk cleaner for Mac, Linux and Windows",
    template: "%s | Ballast",
  },
  description,
  applicationName: "Ballast",
  alternates: { canonical: absolute() },
  openGraph: {
    type: "website",
    locale: "en_US",
    siteName: "Ballast",
    title: "Ballast: make room for what’s next",
    description,
    url: absolute(),
    images: [
      {
        url: absolute("og.png"),
        width: 1200,
        height: 630,
        alt: "Ballast: make room for what’s next. The disk drawn as a deck of blocks.",
      },
    ],
  },
  twitter: {
    card: "summary_large_image",
    title: "Ballast: make room for what’s next",
    description,
    images: [absolute("og.png")],
  },
  robots: { index: true, follow: true },
  icons: { icon: asset("icon.png"), apple: asset("icon.png") },
};
export default function RootLayout({
  children,
}: Readonly<{ children: React.ReactNode }>) {
  return (
    <html lang="en" className={`${inter.variable} ${barlow.variable}`}>
      <body>
        <a className="skip-link" href="#main">
          Skip to content
        </a>
        <Header />
        {children}
        <Footer />
      </body>
    </html>
  );
}
