# Release evidence role template

English / [한국어](approval-roles.ko.md)

These roles define responsibilities only. Assign actual authorized people and organizational responsibilities before any real release evaluation.

| Role | Responsibility |
|---|---|
| Release author | Produce the signed manifest, source version and dependency inventory. |
| Test operator | Execute the declared cases and record original measurements and evidence. |
| Independent reviewer | Review scope, acceptance criteria, traceability and exceptions. |
| Release authority | Decide whether the reviewed evidence supports advancing the release gate. |

The offline replay does not assign these roles or approve an installation. The evidence inventory and synthetic canary report remain artifacts for review.
