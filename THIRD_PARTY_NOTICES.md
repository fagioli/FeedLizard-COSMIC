# Third-party notices

FeedLizard uses open-source Rust crates, desktop services and artwork.
[Cargo.lock](Cargo.lock) records the resolved dependency versions and
source revisions. Each dependency retains its own copyright and license.

## Desktop interface and artwork

- [libcosmic](https://github.com/pop-os/libcosmic) uses the Mozilla Public
  License 2.0. The included [Iced](https://github.com/pop-os/iced) toolkit
  uses the MIT license. Copyright 2019 Héctor Ramón, Iced contributors.
- [Cosmic Icons](https://github.com/pop-os/cosmic-icons) by
  [System76](https://system76.com/) are licensed under
  [Creative Commons Attribution-ShareAlike 4.0 International](https://creativecommons.org/licenses/by-sa/4.0/).
  The packaging script copies the scalable icons as a fallback theme.
- Open Sans and Noto Sans Mono embedded by libcosmic use the SIL Open Font
  License 1.1. Open Sans is copyright 2020 The Open Sans Project Authors.
  Digitized data copyright © 2010–2011, Google Corporation. Noto Sans Mono
  is copyright 2015 Google LLC. All Rights Reserved.
- The [FeedLizard application icon](TRADEMARKS.md) has its own branding terms.

## Software components

| Component | License |
| --- | --- |
| ashpd and zbus | MIT |
| rusqlite and bundled SQLite | MIT for rusqlite, public domain for SQLite |
| reqwest | MIT or Apache-2.0 |
| Rustls | Apache-2.0, ISC or MIT |
| html5ever and scraper | MIT or Apache-2.0 for html5ever, ISC for scraper |
| image | MIT or Apache-2.0, with separate licenses for codecs |
| Jiff | Unlicense or MIT |
| nostr, nostr-sdk and oo7 | MIT |
| flate2 | MIT or Apache-2.0 |

Transitive dependencies also include software under BSD, Unicode, Zlib, CC0
and other terms. Preserve the license and attribution files distributed with
the corresponding packages. The
[asset installation script](scripts/install-cosmic-assets.sh) copies the
toolkit, font and icon notices into the package documentation directory.
Review the complete resolved dependency graph for each build you distribute.
This summary does not replace upstream license texts.
