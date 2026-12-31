import Link from "next/link";
import { github } from "@/lib/site";
import { pageMetadata } from "@/lib/metadata";
export const metadata = pageMetadata(
  "Privacy",
  "How Ballast handles local disk data, optional usage sharing, update checks, and website requests.",
  "privacy/",
);
export default function Privacy() {
  return (
    <main id="main" className="article-shell">
      <Link className="breadcrumb" href="/">
        Ballast / Privacy
      </Link>
      <h1>
        Your files stay yours.
      </h1>
      <p className="lede">
        Ballast’s disk index and cleanup work stay local. Network features are
        explained separately so you can choose what to enable.
      </p>
      <h2>Disk data</h2>
      <p>
        The index, settings, cleanup history, and growth records are stored in
        Ballast’s own folder on your computer: Application Support on a Mac, and
        your account’s data folder on Linux and Windows. Disk indexing does not
        upload your file names, paths, or disk contents.
      </p>
      <h2>Health and vulnerability checks</h2>
      <p>
        Drive health and Mac security checks stay on your Mac. Review Packages
        reads local Homebrew receipts without contacting a server. If you then
        confirm an online vulnerability check, Ballast sends only the reviewed
        package names, installed versions, and Homebrew ecosystem to api.osv.dev.
        OSV also receives your IP address. No file paths, receipts, disk metrics,
        or Mac app inventory are uploaded.
      </p>
      <p>
        On Linux and Windows, and in the <code>ballast</code> command there,
        the check also covers packages of other languages. Only names that are
        clearly public are sent, and again only after a yes each time.
      </p>
      <p>
        Consent applies to each check, separately from usage sharing and app
        update preferences. Requests use an ephemeral session without cookies
        or persistent response caching. Results remain in memory. Opening an
        advisory link contacts OSV in your browser.
      </p>
      <h2>Anonymous usage data on the Mac</h2>

      <p>
        Anonymous usage data is on by default in the Mac app. Ballast says so
        before anything is sent, with a button that turns it off. It uses PostHog
        for defined usage events with fixed-list values, booleans, and ranges. File names, paths, and exact sizes are excluded. Settings →
        Privacy shows what can be sent and the queued events, and lets you turn
        sharing off. The Linux and Windows version sends no usage data at all.
      </p>
      <h2>Update checks and developer tools</h2>
      <p>
        Automatic app update checks are opt-in on the Mac, and the Linux and
        Windows version never checks. A manual update check contacts
        the release service when you request it. Homebrew update checks and
        package operations contact Homebrew and relevant package sources when
        requested.
      </p>
      <h2>This website</h2>
      <p>
        This site does not add analytics scripts, advertising trackers, or
        tracking cookies. Fonts and visual assets are served with the site.
        GitHub Pages hosts the website and may process standard request
        information under{" "}
        <a href="https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement">
          GitHub’s privacy statement
        </a>
        . Following a GitHub or other external link opens a service with its own
        policies.
      </p>
      <h2>Inspect the implementation</h2>
      <p>
        The <a href={`${github}/blob/main/docs/privacy.md`}>app’s privacy documentation</a> and{" "}
        <a href={`${github}/blob/main/Sources/Ballast/Telemetry.swift`}>
          public repository
        </a>{" "}
        explain the events and controls. If you spot a mismatch, please{" "}
        <a href={`${github}/issues`}>open an issue</a>.
      </p>
    </main>
  );
}
