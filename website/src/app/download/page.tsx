import Link from "next/link";
import { IconArrowUpRight, IconBrandApple } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { pageMetadata } from "@/lib/metadata";
import { download, github, releases } from "@/lib/site";
export const metadata = pageMetadata(
  "Download Ballast for Mac, Linux and Windows",
  "Download the free, open-source Ballast disk cleaner for macOS 26 and later, or try the preview for Linux and Windows. Requirements and first steps.",
  "download/",
);
export default function Download() {
  return (
    <main id="main" className="article-shell">
      <Link href="/" className="breadcrumb">
        Ballast / Download
      </Link>
      <h1>Get Ballast.</h1>
      <p className="lede">
        The whole app, free and open source. For the Mac, and as a preview for
        Linux and Windows.
      </p>
      <div className="download-callout">
        <h2 style={{ marginTop: 0 }}>Mac</h2>
        <p>macOS 26 or later, on Apple silicon or Intel.</p>
        <Button asChild size="lg">
          <a href={download}>
            <IconBrandApple size={20} />
            Download Ballast.zip
          </a>
        </Button>
        <p>
          <a href={releases}>What’s new, and the checksum</a>
        </p>
      </div>
      <div className="download-callout" id="linux-windows">
        <h2 style={{ marginTop: 0 }}>Linux and Windows, a preview</h2>
        <p>
          For 64-bit Intel and AMD computers. The files are on the latest
          release’s page, under Assets.
        </p>
        <table className="comparison-table">
          <tbody>
            <tr>
              <th scope="row">Ubuntu 22.04 and newer, and systems like it</th>
              <td>The .deb</td>
            </tr>
            <tr>
              <th scope="row">Other Linux</th>
              <td>The .tar.gz. It needs a Vulkan driver</td>
            </tr>
            <tr>
              <th scope="row">Windows</th>
              <td>
                The .zip. Unpack it and open Ballast.exe. It isn’t signed, so
                SmartScreen warns first
              </td>
            </tr>
          </tbody>
        </table>
        <Button asChild variant="outline" size="lg">
          <a href={releases}>
            Open the latest release
            <IconArrowUpRight size={18} />
          </a>
        </Button>
        <p>
          It passes its tests on both systems, but it’s new. No real phone,
          password prompt or commercial Windows uninstaller has been tried with
          it. Photos, snapshots and apps are removed for good, so have a backup
          before you use those pages. These versions don’t update themselves.
        </p>
      </div>
      <h2>New in 0.20</h2>
      <ul>
        <li>
          A new engine, written in Rust. It scans, reads and cleans on all
          three systems.
        </li>
        <li>
          A new look on the Mac: Home draws your disk as a solid block and says
          what to do first.
        </li>
        <li>
          Photos and videos on a phone connected by cable, to copy, move or
          delete.
        </li>
        <li>The first app for Linux and Windows.</li>
      </ul>
      <h2>First steps on a Mac</h2>
      <ol>
        <li>Unzip Ballast.zip and move Ballast to Applications.</li>
        <li>
          Open it. Releases are signed with a Developer ID and notarized by
          Apple.
        </li>
        <li>
          To measure Mail, Photos and app data too, turn on Ballast in System
          Settings, Privacy &amp; Security, Full Disk Access, then reopen it.
        </li>
        <li>Let the first scan finish. It takes about two minutes for 500 GB.</li>
      </ol>
      <p>
        You can start without granting anything. Ballast names the folders it
        can’t read.
      </p>
      <h2>Updates are your choice</h2>
      <p>
        The Mac app asks before it checks for updates by itself. You can always
        choose Check for Updates… in the Ballast menu. Each update is checked
        against the signing key built into the app.
      </p>
      <h2>Build it yourself</h2>
      <p>
        The source and the steps are in the{" "}
        <a href={github}>Ballast repository</a>, under AGPL-3.0. Before your
        first cleanup, read{" "}
        <Link href="/guides/safe-mac-cleanup/">how to clean carefully</Link>.
      </p>
    </main>
  );
}
