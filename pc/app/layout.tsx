import "./globals.css";
import AppShell from "./components/AppShell";
import { themeInitScript } from "./lib/theme";

export const metadata = {
  title: "UberDisplay Host",
  description: "UberDisplay host: use an Android device as a second display for this PC.",
  icons: { icon: "/mark.svg" },
};

export default function RootLayout({
  children,
}: {
  children: React.ReactNode;
}) {
  return (
    // The theme script sets data-theme before first paint, so the server markup differs there.
    <html lang="en" suppressHydrationWarning>
      <head>
        <script dangerouslySetInnerHTML={{ __html: themeInitScript }} />
        <link rel="preload" href="/fonts/CormorantGaramond-latin.woff2" as="font" type="font/woff2" crossOrigin="anonymous" />
        <link rel="preload" href="/fonts/Inter-latin.woff2" as="font" type="font/woff2" crossOrigin="anonymous" />
      </head>
      <body>
        <AppShell>{children}</AppShell>
      </body>
    </html>
  );
}
