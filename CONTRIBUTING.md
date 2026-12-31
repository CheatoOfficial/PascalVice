# Contributing to PascalVice

PascalVice welcomes testing on real hardware, docs and translations, bug triage, focused fixes, and graphics or performance research. You don't need a GTX 1080 Ti to contribute. If you haven't tested a change on Pascal hardware, say so.

<p align="center">
  <img src="docs/art/contributor-flow.svg" alt="Contributor loop: report or measure, branch, run the smallest test, open a draft PR with evidence, then review and ship." width="1180">
</p>

Please follow the [code of conduct](CODE_OF_CONDUCT.md), the [security policy](SECURITY.md), and the evidence and privacy rules below. GitHub is the canonical tracker; don't duplicate reports on the source mirrors or legacy archives.

## Find work

- Search [open and closed issues](https://github.com/CheatoOfficial/PascalVice/issues?q=is%3Aissue) and [pull requests](https://github.com/CheatoOfficial/PascalVice/pulls) before starting.
- Look for [good first issues](https://github.com/CheatoOfficial/PascalVice/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22) or [help wanted](https://github.com/CheatoOfficial/PascalVice/issues?q=is%3Aissue+is%3Aopen+label%3A%22help+wanted%22). If these are empty, a precise repro, a broken documentation link, or a focused test is a useful start.
- For a larger change, open or comment on an issue first: explain the problem, affected hardware or users, proposed scope, and how you'd verify the result. Ask before porting a large upstream change or changing a graphics default.

## Report an issue

Pick the appropriate [issue template](https://github.com/CheatoOfficial/PascalVice/issues/new/choose). See [support](docs/support.md) for troubleshooting and log redaction, and the [benchmark protocol](docs/benchmarking.md) for performance or stability data. If you reproduce an existing bug, add your hardware and a new data point there instead of opening a duplicate. Keep reports to one issue, regression, or workload at a time.

Only attach material you are authorized to publish. Redact secrets, paths, usernames and install IDs without removing diagnostic context. Do not attach game files, saves, proprietary shaders, unredacted memory dumps, or links to unauthorized downloads.

## Submit a pull request

1. Fork the GitHub repository, start a branch from current `main`, and keep each PR to one coherent change. Use a draft if validation is pending.
2. Follow the [development guide](docs/development.md). Add a regression test where practical; update user-facing docs for any changed settings, defaults, outputs, or limitations. Don't include build artifacts, caches, runtime downloads, saves, local logs, or unrelated formatting.
3. For a port, link the source project and exact commit or PR, attribute its authors, preserve licence notices and describe what changed or was left out. Update [CREDITS.md](CREDITS.md) when applicable, and [CARRY.md](CARRY.md) if the change is listed there. Do not port material you cannot redistribute.
4. Describe the behaviour before and after, link any related issue, and include the actual commands and outcomes. For visual, performance or stability claims, provide matched evidence, hardware and drivers, conditions and limitations. Distinguish local tests from upstream claims; list what you did not test.
5. Open the PR against `main` and use its checklist. Use `Fixes #…` only if merging resolves the issue. Keep separate fixes separate rather than hiding them in a backport.

## AI-assisted work

Agents may help with tests, documentation, investigations, or implementation. Give them [AGENTS.md](AGENTS.md) and a narrow task. The person submitting the PR must review the entire diff, verify its attribution and test claims, and be able to explain and maintain it. Briefly disclose substantive AI assistance in the PR. Don't file generated bulk issues, paste private logs into external tools, or submit code you haven't reviewed.

By submitting a contribution, you represent you have the right to share it and agree to license it under the applicable project terms in [LICENSE](LICENSE).
