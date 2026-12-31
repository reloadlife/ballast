# Licences

Ballast is AGPL-3.0-only. Everything the app contains may be distributed under it:

| What | Licence |
|---|---|
| [GPUI](https://crates.io/crates/gpui) 0.3.0 and its platform and renderer crates, from crates.io | Apache-2.0 |
| The other crates | MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, 0BSD, Unicode-3.0, CC0-1.0, MPL-2.0 (`option-ext`), or a choice that includes one of these |
| [Inter](https://github.com/rsms/inter) and [Barlow Condensed](https://github.com/jpt/barlow), subset | SIL Open Font License 1.1, in `assets/fonts/LICENSE` |
| [Lucide](https://lucide.dev) icons | ISC, in `assets/icons/LICENSE` |

Apache-2.0 and MPL-2.0 can be combined with the GPL family from version 3, and so with the AGPL-3.0.

Packages carry the licence texts of every crate in `THIRD-PARTY.txt`, which `packaging/third-party.py` makes from the exact versions in `Cargo.lock` and which fails on a licence that isn't on its list.
