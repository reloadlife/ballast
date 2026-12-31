import Link from "next/link";
import { github } from "@/lib/site";
export function Footer() {
  return (
    <footer className="site-footer">
      <div>
        <div>
          <Link className="brand" href="/">
            Ballast
          </Link>
          <p>Independent, free and open source.</p>
        </div>
        <nav aria-label="Footer navigation">
          <Link href="/download/">Download</Link>
          <Link href="/guides/">Guides</Link>
          <Link href="/cleanmymac-alternative/">CleanMyMac alternative</Link>
          <Link href="/privacy/">Privacy</Link>
          <a href={github}>GitHub</a>
          <a href={`${github}/blob/main/LICENSE`}>AGPL-3.0 license</a>
        </nav>
      </div>
    </footer>
  );
}
