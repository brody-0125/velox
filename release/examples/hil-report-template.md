# External HIL evidence template

English / [한국어](hil-report-template.ko.md)

Use the [JSON template](hil-report-template.json) to inventory externally executed hardware-in-the-loop (HIL) test evidence. All listed cases begin as NOT_RUN. The template does not imply that Velox meets their acceptance criteria.

Provide the actual board, build and software revisions, execution timestamp and clock basis, test case version, operator and independent reviewer. Record the measurement method and expected result before assigning an outcome. Store each case's evidence under the declared basename. Compare the file digest with a trusted reference to check the bytes. Review the measurements separately to judge the result.

The [inventory script](../../scripts/collect_hil_report.py) calculates hashes for the supplied files and marks them PROVIDED_UNREVIEWED. Missing evidence remains NOT_PROVIDED; the exit gate stays HOLD. It never fabricates a test pass, supplies the current host's metadata as the target's provenance, or invokes hardware.

The template is not a regulatory submission format. Safety and release approvals require the applicable system-specific evidence contract.
