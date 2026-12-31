"use client";
import { useRef, useState } from "react";
import { asset } from "@/lib/site";

const pages = [
  { id: "home", name: "Home", alt: "Home: 228.73 GB free, the disk drawn as blocks, and what's worth doing first." },
  { id: "clean-up", name: "Clean Up", alt: "Clean Up: caches with a tick, a verdict, a path, a reason and a size for each." },
  { id: "explorer", name: "Explorer", alt: "Explorer: a map and a list of folders by size." },
  { id: "duplicates", name: "Duplicates", alt: "Duplicates: large files with the same contents, and the copy that stays." },
];

export function AppGallery() {
  const [open, setOpen] = useState(0);
  const tabs = useRef<(HTMLButtonElement | null)[]>([]);
  return (
    <figure className="gallery">
      <div role="tablist" aria-label="Pages of the Linux and Windows app" className="gallery-tabs">
        {pages.map(({ id, name }, i) => (
          <button
            key={id}
            ref={(tab) => void (tabs.current[i] = tab)}
            type="button"
            role="tab"
            id={`tab-${id}`}
            aria-selected={open === i}
            aria-controls="gallery-page"
            tabIndex={open === i ? 0 : -1}
            onClick={() => setOpen(i)}
            onKeyDown={(event) => {
              const by = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
              if (!by) return;
              const next = (i + by + pages.length) % pages.length;
              setOpen(next);
              tabs.current[next]?.focus();
            }}
          >
            {name}
          </button>
        ))}
      </div>
      <div role="tabpanel" id="gallery-page" aria-labelledby={`tab-${pages[open].id}`}>
        <img
          src={asset(`app/linux-${pages[open].id}.webp`)}
          width="1680"
          height="1170"
          loading="lazy"
          alt={pages[open].alt}
        />
      </div>
      <figcaption>The app on Linux, with sample files. Windows has the same one.</figcaption>
    </figure>
  );
}
