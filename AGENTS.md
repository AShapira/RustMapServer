# RustMapServer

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
