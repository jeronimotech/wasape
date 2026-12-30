# For coding agents

wasape is an unofficial, open-source WhatsApp API in Rust, with its own protocol engine.

**To deploy or use wasape**, read <https://wasape.com/llms.txt>: guides for Docker, Railway, AWS, Azure, Google Cloud and Kubernetes, and the API. The sources of those pages are in `site/src/` and `docs/`; the manifests, in `deploy/`.

**To change this code**, read this first.

## Where the code may come from

Read [CONTRIBUTING.md](CONTRIBUTING.md) before touching anything about WhatsApp. In short:

- Do not copy or translate code from any other WhatsApp implementation, whatever its license, and do not use what you remember of it.
- Do not read the source of copyleft Signal libraries. Use the public specifications.
- Do not decompile or instrument Meta's apps, nor use material taken from them.
- Protocol facts come from `specs/`. If something is not there, say so instead of guessing.

## Layout

- `crates/wasape-core`: the protocol, with no I/O. Input from the network must never make it panic.
- `crates/wasape-engine`: connection, sessions and sending, on tokio.
- `crates/wasape-server`: REST API, queue, webhooks, accounts and panel.
- `crates/wasape-proto`: protobuf schemas and token dictionaries.
- `specs/`: what we know of the protocol, and what was checked with live accounts.

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
WASAPE_TEST_POSTGRES=postgres://… cargo test -p wasape-server   # the same tests on Postgres
python3 site/build.py --check                                   # needs markdown-it-py==4.0.0
```

## Rules that are easy to miss

- `unsafe`, `unwrap` and `panic!` are not allowed outside tests.
- Queries go through `crate::db::query` and must work on SQLite and on Postgres. A schema change needs a migration in both folders of `crates/wasape-server/migrations/`.
- Routes about a number are `/instances/{id}/…`: ownership is checked by that name. A new route also goes in `docs/openapi.json` and `docs/api.md`; a test fails otherwise.
- Message contents and secrets are written with `vault::seal` and read as `vault::Text` or `vault::Bytes`.
- Phone numbers, LIDs, keys and captures never go in commits.
- Sign off commits: `git commit -s`.
