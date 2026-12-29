# 로컬 검증 자료 묶음

[English](evidence-bundles.md) / 한국어

저장소 루트에서 Python 3.11 이상으로 실행합니다. 버전 2에서는 각 검사에 요구 사항, 검토 단계와 자료 파일을 연결합니다. 의존성 목록을 제외한 모든 파일은 검사에 연결해야 합니다.

```sh
work=$(mktemp -d)
printf 'synthetic replay observation\n' > "$work/replay.txt"
cat > "$work/evidence.json" <<'JSON'
{
  "checks": [
    {
      "id": "replay-check",
      "requirements": ["replay-integrity"],
      "gates": ["local-review"],
      "files": ["replay.txt"],
      "status": "recorded",
      "reason": null
    },
    {
      "id": "target-check",
      "requirements": ["target-behavior"],
      "gates": ["target-review"],
      "files": [],
      "status": "unknown",
      "reason": "Target hardware was not available"
    }
  ],
  "build": {
    "source_revision": null,
    "toolchain": null,
    "dependency_inventory": null
  },
  "retention": {"policy_reference": null, "retain_until": null},
  "correction": null
}
JSON
python3 scripts/package_audit_bundle.py --out "$work/evidence.tgz" \
  --metadata "$work/evidence.json" "$work/replay.txt"
python3 scripts/package_audit_bundle.py --verify "$work/evidence.tgz"
```

검토자는 묶음과 별도로 보관한 세대 ID를 `--expected-generation`으로 전달합니다. 파일이나 참조를 고칠 때는 새 묶음을 만들고 바로 앞 세대를 제출합니다. 전체 이력이 필요하면 이전 묶음을 따로 보관합니다.

`--metadata`를 생략하면 세대 ID와 추적 색인이 없는 버전 1을 만듭니다. 해시 검사를 통과해도 작성자와 시험 결과는 별도로 검토해야 합니다. 판정은 `HOLD`로 유지합니다.

## 영문 세부 절차와 자료

- [메타데이터 수정](evidence-bundles.md#read-or-change-metadata)
