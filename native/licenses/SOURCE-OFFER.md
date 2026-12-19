# MPL source material

## Python packages

For the bundled memory service, download the following upstream source archives directly from PyPI (no account required). SHA-256 values refer to the source archives, not installed wheels. License texts are also included in each package’s `.dist-info` directory.

| Package | Source | SHA-256 |
| --- | --- | --- |
| certifi 2025.10.5 | [Source](https://files.pythonhosted.org/packages/4c/5b/b6ce21586237c77ce67d01dc5507039d444b630dd76611bbca2d8e5dcd91/certifi-2025.10.5.tar.gz) | `47c09d31ccf2acf0be3f701ea53595ee7e0b8fa08801c6624be771df09ae7b43` |
| orjson 3.12.0 | [Source](https://files.pythonhosted.org/packages/0f/f3/742fb1f62b825f2c010697eaf4e828004bc2a81e7e806666989c132c7c42/orjson-3.12.0.tar.gz) | `d14203fb1aae2ad9b3d52f8a0e82aeb10197ef1c9bc61da7f358bd70b00123d5` |
| tqdm 4.67.1 | [Source](https://files.pythonhosted.org/packages/a8/4b/29b4ef32e036bb34e4ab51796dd745cdba7ed47ad142a9f4a1eb8e0c744d/tqdm-4.67.1.tar.gz) | `f8aef9c52c08c13a65f30ea34f4e5aac3fd1a34959879d7e59e63027286627f2` |

## Rust packages

This document describes proposed release contents. The current repository contains preparation materials; a release must actually include its corresponding source and notices for every recipient, without registration or payment. When a candidate contains the following files, recipients can obtain the unmodified upstream source directly from that candidate at:

- `licenses/sources/option-ext-0.2.0.crate`
- `licenses/sources/dwrote-0.11.5.crate`

The corresponding current repository paths are `native/licenses/sources/option-ext-0.2.0.crate` and `native/licenses/sources/dwrote-0.11.5.crate`. These archives are the original, unmodified registry packages; their identities, SHA-256 hashes and upstream URLs are in `native/licenses/source-selection.json` in the repository. The corresponding license texts remain in `native/licenses/rust/pkg/option-ext-0.2.0/` and `native/licenses/rust/pkg/dwrote-0.11.5/`; the release must include the applicable texts and notices.

The archive identities match `native/gpui/Cargo.lock`. Actual Pion build inputs, target/link scope and any modifications have yet to be established. G7 must identify the actual covered source, include any actual modifications or patches and all applicable notices, and verify the final package and recipient access. Preparation alone grants no release approval.

## Withheld archive

The original `cbindgen-0.28.0.crate` matches the lock checksum but is withheld from repository and candidate distribution pending review: `src/bindgen/reserved.rs` attributes its keyword list to cppreference, and its applicable provenance and redistribution conditions have not been resolved. Its tests also contain substantial fixtures and generated expectations whose individual provenance has not been exhaustively reviewed. See `source-selection.json` for the upstream URL and checksum. Resolve the provenance and applicable notices before choosing a compliant source delivery for a candidate that requires it.
