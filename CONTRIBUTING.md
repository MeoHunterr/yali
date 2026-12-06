# Contributing to `yali`

Contributions are welcome via pull requests against `main`.

## Verification Requirements

Before opening a pull request, ensure all checks pass locally with zero warnings:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Follow the architectural boundaries in [ARCHITECTURE.md](ARCHITECTURE.md) and the engineering invariants in [RULES.md](RULES.md).

## Contributor License Agreement (CLA)

By submitting a pull request, patch, issue comment containing code, or other contribution to `yali`, you agree to the following terms:

1. **Original Work & Authority:** You certify that your contribution is your original creation (or that you hold all necessary rights and permissions to submit it), and that submitting it does not violate any third-party intellectual property rights or employment agreements.
2. **License Grant:** You grant the project maintainer (**MeoHunterr**) a perpetual, worldwide, non-exclusive, irrevocable, royalty-free copyright and patent license to use, reproduce, modify, display, perform, sublicense, distribute, and relicense your contribution under **GPL-3.0-only** or any alternative open-source or commercial license terms.
3. **No Obligation:** You retain copyright ownership of your own contribution. Maintainers are under no obligation to accept or include any contribution.
4. **As-Is:** Unless required by applicable law, your contribution is provided on an "AS IS" basis without warranties or conditions of any kind.

Every pull request must confirm acceptance via the CLA checkbox in the pull request template.
