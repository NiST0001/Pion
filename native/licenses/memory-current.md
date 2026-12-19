# Hindsight dev4 · Windows x64, macOS arm64/x64 and Linux x64

The four [CI runtime archives](https://github.com/NiST0001/Oneiron/actions/runs/50500135983) have the same 71 package names and versions as the Linux inventory below. See each runtime’s `licenses/wheels.json` for its specific wheel URLs and hashes. The original counts below exclude these supplemental texts:

- obstore 0.8.2: [MIT · Copyright (c) 2024 Development Seed](memory/obstore-MIT.txt) · [upstream py-v0.8.2](https://github.com/developmentseed/obstore/blob/fbaeb7fa772f21e9b8f54b7eeb1f19a3f5b07336/LICENSE).
- opentelemetry-util-http 0.65b0: [Apache-2.0](memory/opentelemetry-Apache.txt) · [upstream v0.65b0](https://github.com/open-telemetry/opentelemetry-python-contrib/tree/a5470c666947acddc24fd4064ec7c1b169dfe8b6). The repository’s additional [BSD-3-Clause notice](memory/opentelemetry-BSD3.txt) is retained separately.
- [MPL source downloads and SHA-256](SOURCE-OFFER.md#python-packages).

## Original Linux x64 inventory

Input: `dependency-notices.json` · SHA-256 `27ac57f91c2ada7a74e9b1b9eda2bdca37956ca4ccacc759e1d1829e6a7109ab`. Source inventory, not a linked binary SBOM or a grant of rights.

Values are package declarations (first line or classifiers), not conclusions. The last column counts entries in `noticePaths` in the original Linux inventory. All 71 `licenseConcluded` entries in the source remain `NOASSERTION`.

| Wheel | Version | Metadata field | Value | Bundled notice paths |
|---|---|---|---|---|
| aiohappyeyeballs | 2.6.1 | License | PSF-2.0 | 1 |
| aiohttp | 3.14.3 | License | Apache-2.0 AND MIT | 2 |
| aiosignal | 1.4.0 | License | Apache 2.0 | 1 |
| alembic | 1.17.1 | License-Expression | MIT | 1 |
| annotated-doc | 0.0.4 | License-Expression | MIT | 1 |
| annotated-types | 0.7.0 | Classifier | License :: OSI Approved :: MIT License | 1 |
| anyio | 4.14.2 | License-Expression | MIT | 1 |
| asgiref | 3.11.0 | License | BSD-3-Clause | 1 |
| asyncpg | 0.30.0 | License | Apache License, Version 2.0 | 1 |
| attrs | 25.4.0 | License-Expression | MIT | 1 |
| certifi | 2025.10.5 | License | MPL-2.0 | 1 |
| charset-normalizer | 3.4.4 | License | MIT | 1 |
| croniter | 6.2.2 | License-Expression | MIT | 1 |
| dateparser | 1.4.2 | License-Expression | BSD-3-Clause | 1 |
| distro | 1.9.0 | License | Apache License, Version 2.0 | 1 |
| fastapi | 0.136.3 | License-Expression | MIT | 1 |
| frozenlist | 1.8.0 | License | Apache-2.0 | 1 |
| googleapis-common-protos | 1.75.0 | License | Apache 2.0 | 1 |
| greenlet | 3.2.4 | License | MIT AND Python-2.0 | 2 |
| h11 | 0.16.0 | License | MIT | 1 |
| httpcore | 1.0.9 | License-Expression | BSD-3-Clause | 1 |
| httpx | 0.28.1 | License | BSD-3-Clause | 1 |
| idna | 3.15 | License-Expression | BSD-3-Clause | 1 |
| jiter | 0.12.0 | Classifier | License :: OSI Approved :: MIT License | 1 |
| json-repair | 0.63.2 | License-Expression | MIT | 1 |
| mako | 1.4.3 | License-Expression | MIT | 1 |
| markdown-it-py | 4.0.0 | Classifier | License :: OSI Approved :: MIT License | 2 |
| markupsafe | 3.0.3 | License-Expression | BSD-3-Clause | 1 |
| mdurl | 0.1.2 | Classifier | License :: OSI Approved :: MIT License | 1 |
| multidict | 6.9.1 | License | Apache License 2.0 | 1 |
| numpy | 2.3.4 | License | Copyright (c) 2005-2025, NumPy Developers. (multiline BSD terms and bundled components; see wheel notices) | 4 |
| obstore | 0.8.2 | Classifier | License :: OSI Approved :: MIT License | 0 |
| openai | 2.24.0 | License | Apache-2.0 | 1 |
| opentelemetry-api | 1.44.0 | License-Expression | Apache-2.0 | 1 |
| opentelemetry-exporter-otlp-proto-common | 1.44.0 | License-Expression | Apache-2.0 | 1 |
| opentelemetry-exporter-otlp-proto-http | 1.44.0 | License-Expression | Apache-2.0 | 1 |
| opentelemetry-exporter-prometheus | 0.65b0 | License-Expression | Apache-2.0 | 1 |
| opentelemetry-instrumentation | 0.65b0 | License-Expression | Apache-2.0 | 1 |
| opentelemetry-instrumentation-asgi | 0.65b0 | License-Expression | Apache-2.0 | 1 |
| opentelemetry-instrumentation-fastapi | 0.65b0 | License-Expression | Apache-2.0 | 1 |
| opentelemetry-proto | 1.44.0 | License-Expression | Apache-2.0 | 1 |
| opentelemetry-sdk | 1.44.0 | License-Expression | Apache-2.0 | 1 |
| opentelemetry-semantic-conventions | 0.65b0 | License-Expression | Apache-2.0 | 1 |
| opentelemetry-util-http | 0.65b0 | License-Expression | Apache-2.0 | 0 |
| orjson | 3.12.0 | License-Expression | MPL-2.0 AND (Apache-2.0 OR MIT) | 3 |
| packaging | 25.0 | Classifier | License :: OSI Approved :: Apache Software License, License :: OSI Approved :: BSD License | 3 |
| pgvector | 0.4.1 | License | MIT | 1 |
| prometheus-client | 0.23.1 | License-Expression | Apache-2.0 AND BSD-2-Clause | 2 |
| propcache | 0.4.1 | License | Apache-2.0 | 2 |
| protobuf | 7.35.1 | License | 3-Clause BSD License | 1 |
| pydantic | 2.12.5 | License-Expression | MIT | 1 |
| pydantic-core | 2.41.5 | License-Expression | MIT | 1 |
| pygments | 2.20.0 | License-Expression | BSD-2-Clause | 1 |
| python-dateutil | 2.9.0.post0 | License | Dual License (classifiers: BSD, Apache) | 1 |
| python-dotenv | 1.2.2 | License | BSD-3-Clause | 1 |
| pytz | 2025.2 | License | MIT | 1 |
| regex | 2026.9.3 | License-Expression | Apache-2.0 AND CNRI-Python | 1 |
| requests | 2.34.2 | License | Apache-2.0 | 2 |
| rich | 14.2.0 | License | MIT | 1 |
| six | 1.17.0 | License | MIT | 1 |
| sniffio | 1.3.1 | License | MIT OR Apache-2.0 | 3 |
| sqlalchemy | 2.0.44 | License | MIT | 1 |
| starlette | 1.3.1 | License-Expression | BSD-3-Clause | 1 |
| toktok-rs | 0.1.3 | License-Expression | MIT | 3 |
| tqdm | 4.67.1 | License | MPL-2.0 AND MIT | 1 |
| typing-extensions | 4.15.0 | License-Expression | PSF-2.0 | 1 |
| typing-inspection | 0.4.2 | License-Expression | MIT | 1 |
| tzlocal | 5.3.1 | License | MIT | 1 |
| urllib3 | 2.8.0 | License-Expression | MIT | 1 |
| wrapt | 1.17.3 | License | BSD | 1 |
| yarl | 1.22.0 | License | Apache-2.0 | 2 |
