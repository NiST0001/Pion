# MPL source material preparation

This document describes proposed release contents. The current repository contains preparation materials; a release must actually include its corresponding source and notices for every recipient, without registration or payment. When a candidate contains the following files, recipients can obtain the unmodified upstream source directly from that candidate at:

- `licenses/sources/option-ext-0.2.0.crate`
- `licenses/sources/dwrote-0.11.5.crate`

The corresponding current repository paths are `native/licenses/sources/option-ext-0.2.0.crate` and `native/licenses/sources/dwrote-0.11.5.crate`. These archives are the original, unmodified registry packages; their identities, SHA-256 hashes and upstream URLs are in `native/licenses/source-selection.json` in the repository. The corresponding license texts remain in `native/licenses/rust/pkg/option-ext-0.2.0/` and `native/licenses/rust/pkg/dwrote-0.11.5/`; the release must include the applicable texts and notices.

The archive identities match `native/gpui/Cargo.lock`. Actual Pion build inputs, target/link scope and any modifications have yet to be established. G7 must identify the actual covered source, include any actual modifications or patches and all applicable notices, and verify the final package and recipient access. Preparation alone grants no release approval.

## Withheld archive

The original `cbindgen-0.28.0.crate` matches the lock checksum but is withheld from repository and candidate distribution pending review: `src/bindgen/reserved.rs` attributes its keyword list to cppreference, and its applicable provenance and redistribution conditions have not been resolved. Its tests also contain substantial fixtures and generated expectations whose individual provenance has not been exhaustively reviewed. See `source-selection.json` for the upstream URL and checksum. Resolve the provenance and applicable notices before choosing a compliant source delivery for a candidate that requires it.
