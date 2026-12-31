import Link from "next/link";
import {
  IconArrowBackUp,
  IconArrowRight,
  IconArrowUpRight,
  IconBrandApple,
  IconBrandUbuntu,
  IconBrandWindows,
  IconShieldCheck,
  IconTrash,
} from "@tabler/icons-react";
import { AppGallery } from "@/components/app-gallery";
import { DiskBlock } from "@/components/disk-block";
import { JsonLd } from "@/components/json-ld";
import { Button } from "@/components/ui/button";
import { faqs } from "@/lib/content";
import { absolute, asset, description, github, releases } from "@/lib/site";

const verdicts = [
  ["safe", "Safe", "App caches, node_modules, DerivedData, old installers", "Cleaned"],
  ["quit", "Quit the app first", "Chrome’s cache while Chrome is open", "Waits for the app to close"],
  ["check", "Check first", "Git repositories, temporary working copies, apps", "Only after you confirm it"],
  ["blocked", "Protected", "App data, keychains, mail, photo libraries, .ssh", "Never cleaned"],
];

export default function Home() {
  return (
    <main id="main">
      <JsonLd
        data={[
          {
            "@context": "https://schema.org",
            "@type": "SoftwareApplication",
            name: "Ballast",
            description,
            applicationCategory: "UtilitiesApplication",
            operatingSystem: "macOS 26 or later; Linux and Windows (preview)",
            url: absolute(),
            downloadUrl: releases,
            isAccessibleForFree: true,
            license: `${github}/blob/main/LICENSE`,
            sameAs: github,
            offers: { "@type": "Offer", price: "0", priceCurrency: "USD" },
            image: absolute("og.png"),
          },
          {
            "@context": "https://schema.org",
            "@type": "FAQPage",
            mainEntity: faqs.map(([question, answer]) => ({
              "@type": "Question",
              name: question,
              acceptedAnswer: { "@type": "Answer", text: answer },
            })),
          },
        ]}
      />

      <section className="hero section-width">
        <div className="hero-copy">
          <h1>Make room for what’s next.</h1>
          <p>
            Ballast shows what fills your disk, says what can safely go and
            why, and cleans it once you agree.
          </p>
          <div className="hero-actions">
            <Button asChild size="lg">
              <Link href="/download/">
                <IconBrandApple size={20} />
                Download for Mac
              </Link>
            </Button>
            <Link className="text-link" href="/download/#linux-windows">
              Linux and Windows preview
              <IconArrowRight size={17} />
            </Link>
          </div>
          <p className="hero-note">
            Free and open source. The engine is written in Rust.
          </p>
        </div>
        <DiskBlock />
      </section>

      <section className="section-width band" id="features">
        <div className="split split-wide">
          <figure className="picture">
            <img
              src={asset("app/mac-home.webp")}
              width="1400"
              height="1365"
              loading="lazy"
              alt="Ballast’s Home on a Mac: 73 GB free, the disk drawn as blocks, and a list that starts with 31 GB of caches and build files that come back safely."
            />
            <figcaption>Home on a Mac, with sample figures.</figcaption>
          </figure>
          <div className="notes">
            <h2>From “disk full” to the full picture.</h2>
            <div>
              <h3>Every folder, measured</h3>
              <p>
                The disk is drawn as one solid object. Each block covers its
                true share, and the bare deck is what’s free.
              </p>
            </div>
            <div>
              <h3>What to do first</h3>
              <p>
                At most five things worth doing, most important first, each
                with one button.
              </p>
            </div>
            <div>
              <h3>What really comes back</h3>
              <p>
                Files can share their data. Ballast measures that, so a row
                says what you get back for certain, not only a folder’s size.
              </p>
            </div>
          </div>
        </div>
      </section>

      <section className="engine" id="engine">
        <div className="section-width split">
          <div>
            <h2>A new engine, written in Rust.</h2>
            <p>
              It scans, reads and cleans on all three systems. On a Mac it
              works behind the same native SwiftUI app.
            </p>
            <p>
              After the first scan, a Mac only looks again at folders that
              changed. Linux and Windows keep no list of changes Ballast can
              read, so there an update reads the disk again.
            </p>
            <Link className="text-link" href="/guides/how-ballast-works/">
              How the engine works
              <IconArrowRight size={17} />
            </Link>
          </div>
          <div>
            <dl className="figures">
              <div>
                <dt>as fast as Ballast’s earlier engine, for a whole disk</dt>
                <dd>1.7 to 2.3×</dd>
              </div>
              <div>
                <dt>of memory at its highest, for 410,000 folders</dt>
                <dd>103 MB</dd>
              </div>
              <div>
                <dt>written to your disk by a full scan, once</dt>
                <dd>42 MB</dd>
              </div>
            </dl>
            <p className="fine">
              From three scans of a virtual M1 Mac’s disk with 1.8 million
              files. Yours will differ. The earlier engine used less memory, 33
              to 37 MB. A hard drive is read by one thread, and at most half
              the processor’s cores are used.
            </p>
          </div>
        </div>
      </section>

      <section className="section-width band" id="platforms">
        <div className="section-heading">
          <h2>Now on Linux and Windows, too.</h2>
          <p>
            An app of its own and the <code>ballast</code> command, for 64-bit
            Linux and Windows. It’s a preview: it passes its tests on both, but
            hardly anyone has used it on their own computer yet.
          </p>
        </div>
        <AppGallery />
        <ul className="systems">
          <li>
            <IconBrandApple />
            <strong>Mac</strong>
            <span>macOS 26 or later. Signed, notarized, updates itself.</span>
          </li>
          <li>
            <IconBrandUbuntu />
            <strong>Linux, preview</strong>
            <span>A .deb for Ubuntu 22.04 and newer, a .tar.gz for others.</span>
          </li>
          <li>
            <IconBrandWindows />
            <strong>Windows, preview</strong>
            <span>A .zip to unpack. It isn’t signed yet, so Windows warns first.</span>
          </li>
        </ul>
        <Link className="text-link" href="/download/">
          All downloads
          <IconArrowRight size={17} />
        </Link>
      </section>

      <section className="section-width band" id="safety">
        <div className="section-heading">
          <h2>It’s your disk. You make the call.</h2>
          <p>
            Everything gets one of four verdicts, with a plain reason. It’s
            checked again right before it goes.
          </p>
        </div>
        <table className="verdicts">
          <thead>
            <tr>
              <th scope="col">Verdict</th>
              <th scope="col">For example</th>
              <th scope="col">What happens</th>
            </tr>
          </thead>
          <tbody>
            {verdicts.map(([id, name, example, result]) => (
              <tr key={id}>
                <th scope="row">
                  <i className={`verdict-${id}`} />
                  {name}
                </th>
                <td>{example}</td>
                <td>{result}</td>
              </tr>
            ))}
          </tbody>
        </table>
        <div className="promises">
          <div>
            <IconTrash />
            <h3>The Trash comes first</h3>
            <p>Files go to the Trash unless you choose to delete them for good.</p>
          </div>
          <div>
            <IconArrowBackUp />
            <h3>A way back</h3>
            <p>
              Put Back returns what’s still in the Trash, never over something
              new. A tool’s own cleanup and deleting for good can’t be undone.
            </p>
          </div>
          <div>
            <IconShieldCheck />
            <h3>Nothing on its own</h3>
            <p>
              Automatic cleaning is off until you turn on a rule and choose
              what it covers.
            </p>
          </div>
        </div>
        <Link className="text-link" href="/guides/safe-mac-cleanup/">
          How cleaning stays careful
          <IconArrowRight size={17} />
        </Link>
      </section>

      <section className="section-width band" id="developers">
        <div className="split">
          <div>
            <h2>For the things you build, too.</h2>
            <p>
              Old projects keep their build folders. Ballast knows{" "}
              <code>node_modules</code>, <code>target</code>,{" "}
              <code>.next</code>, <code>DerivedData</code> and many more, and
              looks at what’s beside a folder before it trusts the name.
            </p>
            <p>
              It also covers npm, pnpm, Bun, pip, uv, Cargo, Go and Gradle,
              Docker images, local AI models, coding agents and Git worktrees.
            </p>
            <Link className="text-link" href="/guides/developer-cache-cleanup/">
              Developer cleanup
              <IconArrowRight size={17} />
            </Link>
          </div>
          <div>
            <pre className="terminal" tabIndex={0} aria-label="Commands of the ballast command line">
              <code>
                <b>ballast status</b>
                {"\n"}Free space, and what’s safe to clean{"\n\n"}
                <b>ballast list</b>
                {"\n"}What can be cleaned, with a verdict for each{"\n\n"}
                <b>ballast clean --safe</b>
                {"\n"}A preview. Add --yes to move it to the Trash{"\n\n"}
                <b>ballast mcp</b>
                {"\n"}The same, for AI agents
              </code>
            </pre>
            <p className="fine">
              An AI agent can look and move safe items to the Trash. It can’t
              delete anything for good.
            </p>
          </div>
        </div>
      </section>

      <section className="section-width band" id="monitor">
        <div className="split split-wide">
          <figure className="picture">
            <img
              src={asset("app/linux-performance.webp")}
              width="1680"
              height="1170"
              loading="lazy"
              alt="The Performance page: processor and memory use, a bar for each core, disk, network and heat, and the busiest apps."
            />
            <figcaption>Performance, on Linux.</figcaption>
          </figure>
          <div className="notes">
            <h2>See what’s busy, and what’s wearing out.</h2>
            <div>
              <h3>Performance</h3>
              <p>
                Processor, memory, disk, network, heat and the apps behind it.
                On a Mac it’s in the menu bar as well.
              </p>
            </div>
            <div id="health">
              <h3>Health</h3>
              <p>
                What your drives say about themselves, and whether encryption
                and the firewall are on. A reading that isn’t there is shown as
                unavailable, never as passed.
              </p>
            </div>
            <Link className="text-link" href="/guides/mac-health-checks/">
              What Health checks, and what it doesn’t
              <IconArrowRight size={17} />
            </Link>
          </div>
        </div>
      </section>

      <section className="faq section-width band">
        <h2>Before you clean.</h2>
        <div>
          {faqs.map(([question, answer]) => (
            <details key={question}>
              <summary>
                {question}
                <span aria-hidden="true">+</span>
              </summary>
              <p>{answer}</p>
            </details>
          ))}
          <Link href="/guides/" className="text-link">
            More answers in the guides
            <IconArrowRight size={17} />
          </Link>
        </div>
      </section>

      <section className="closing section-width band">
        <h2>Free, and open to look inside.</h2>
        <p>
          No subscription and no locked features. Read the safety rules, build
          it yourself, or help make it better.
        </p>
        <div className="hero-actions">
          <Button asChild size="lg">
            <Link href="/download/">Get Ballast</Link>
          </Button>
          <a className="text-link" href={github}>
            Source on GitHub
            <IconArrowUpRight size={17} />
          </a>
        </div>
      </section>
    </main>
  );
}
