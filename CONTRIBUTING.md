# Contributing to wasape

Thanks for helping! wasape's engine is written **from scratch**, so the origin of every line matters. Please read this whole page.

## 1. Developer Certificate of Origin (DCO)

Every commit must carry a `Signed-off-by` line ([DCO 1.1](https://developercertificate.org/)):

```sh
git commit -s -m "core: add noise handshake state"
```

CI rejects PRs with unsigned commits.

## 2. Allowed and forbidden sources

The full rule is in [`docs/research/00-consolidado.md` §4.3](docs/research/00-consolidado.md). In short:

**Forbidden**
- Decompiling, disassembling, instrumenting or extracting data from Meta's proprietary clients (WhatsApp Desktop, iOS, Android), and using material others extracted from them (dumps, protos pulled from APKs, etc.).
- Copying or translating code from **any** existing WhatsApp implementation, including MIT ones (Baileys, whatsapp-rust, etc.). wasape's WhatsApp-specific code is original.
- Reading the source of copyleft Signal libraries (signalapp/libsignal, go.mau.fi/libsignal, libsignal-node). For Signal, use only the public specifications at signal.org/docs.

**Allowed**
- Public protocol specifications (Signal, Noise), RFCs.
- Observing the protocol with **your own** test accounts (captures, replay, black-box tests). Captures must never contain third-party data and are never committed raw.
- Documentation, issues, changelogs and observable behavior of existing projects. Write what you learn as a behavior note in `specs/`; prefer that someone else implements from the note.
- Generic, non-WhatsApp crates (RustCrypto, dalek, tokio, axum, sqlx, prost…) under permissive licenses.

If you have ever read code from whatsmeow, a copyleft libsignal, or decompiled a Meta client, say so in your first engine PR so maintainers can assign you components outside that area.

## 3. Pull requests

- Fill in the provenance section of the PR template.
- Engine PRs (`crates/wasape-core`, `wasape-engine`, `wasape-proto`) need two approvals.
- `cargo fmt`, `cargo clippy -- -D warnings` and `cargo test` must pass.
- The engine must never panic on input from the network: no `unwrap`, no `panic!`.
- No binaries, packet captures or dumps in the repository.

## 4. Reporting contamination

If you think code entered the repo from a forbidden source, open a private security advisory. We freeze the affected code, audit it and have someone else rewrite it.
