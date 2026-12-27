# RustMapServer

## Project tracking

Use [RustMapServer issues](https://github.com/AShapira/RustMapServer/issues)
for the work record and the
[RustMapServer board](https://github.com/users/AShapira/projects/1/views/2)
for status. Add new issues to this project and verify their status. Search
open and closed issues before filing. Update a matching issue instead of
duplicating it. Publish only when the user authorizes GitHub updates. Keep
private conversations, local paths, credentials and restricted data out of
public issues. A request for suggestions alone does not authorize publication.

- When asked to save an idea, record the problem, expected benefit, open
  questions and next decision. Keep it in **Ideas** without a milestone
  until accepted. For experiments, preserve the baseline, method, measured
  results, limitations and eventual decision in the issue.
- For bugs, include affected versions, minimal reproduction steps, expected
  and observed behavior, and a regression check. For tasks, define the
  outcome and acceptance checks. Split independent fixes into separate
  issues and link related work or sub-issues to a common parent.
- Assign relevant type labels (`idea`, `research`, `enhancement`, `bug`,
  `performance`, `security`, `documentation`, `technical-debt`) and labels
  for the affected components or topics (`basemap`, `renderer`, `viewer`,
  `wms`, `wmts`, `features-api`, `deployment`, `builder`, `architecture`,
  `gdal`, `s-57`, `s-100`, `raster`, `vector-tiles`).
  Use one priority label, normally `P2-normal`.
  Reserve `P0-critical` for immediate action, `P1-high` for urgent or
  high-impact work and `P3-low` for minor improvements.
- Put accepted work in **Backlog**. Move work selected for the upcoming
  release to **Next release** and assign its version milestone. Use
  **In progress** during implementation, **Testing** during verification
  and **Done** after resolution. Record the reason for declined ideas.
- Read the issue and linked decisions before implementation. Reference
  `#N` in related commits and pull requests. Use `Closes #N` only when
  merging will resolve the whole issue. Record validation results, links
  to the change and remaining work before closing. Keep partial work open.
- Before a release, review the target milestone and **Next release** for
  unresolved work. Report discrepancies and confirm any scope changes with
  the user. Planning priorities do not change the vulnerability policy.

## Release vulnerability policy

For every release, run the project’s vulnerability scans before publishing.
Only **Critical** and **High** findings block a release, even when no fix is
available. Report all other findings, including **Medium** and **Low**, and
proceed if the remaining release checks pass.

Keep both original Grype reports. The temporary SQLite OpenVEX assessment
applies only to the tested FTS5-free library by SHA-256 and the five advisories
listed in `tests/scan_image.py`. Report these separately as not affected. All
other High and Critical findings still block publication. Retire the assessment
when the fixed Alpine package replaces this build.

## Offline manual review

For every code change, check whether the offline manual in `viewer/manual/`
needs an update. Review the affected workflows, defaults, examples, figures,
deployment instructions and service contracts. Update them in the same change
whenever behavior or user guidance changes. If no update is needed, note why
in the change summary. Run `python3 tests/manual.py` and verify any changed
examples against the server. Keep the manual usable without internet access.
