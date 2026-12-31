import Link from "next/link";
import { IconBrandGithub } from "@tabler/icons-react";
import { asset, github } from "@/lib/site";
import { Button } from "./ui/button";
export function Header() {
  return (
    <header className="site-header">
      <Link href="/" className="brand" aria-label="Ballast home">
        <img src={asset("icon.png")} width="34" height="34" alt="" />
        Ballast
      </Link>
      <nav aria-label="Main navigation">
        <Link href="/#features">Features</Link>
        <Link href="/#engine">Engine</Link>
        <Link href="/#platforms">Linux and Windows</Link>
        <Link href="/guides/">Guides</Link>
        <a href={github} aria-label="Source on GitHub">
          <IconBrandGithub size={20} />
        </a>
      </nav>
      <Button asChild size="sm">
        <Link href="/download/">Download</Link>
      </Button>
    </header>
  );
}
