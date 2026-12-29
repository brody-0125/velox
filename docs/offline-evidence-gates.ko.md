# G1–G7 검토 기록

[English](offline-evidence-gates.md) / 한국어

[버전 2 자료 묶음](evidence-bundles.ko.md)에 G1부터 G7까지 연결합니다. 묶음 외부에서 확인한 세대 ID를 사용하고 수정본이라면 `--previous`에 바로 앞 묶음을 지정합니다. 아래 날짜는 예시이므로 실제 검토 기준일에 맞춥니다.

```sh
python3 scripts/review_evidence_gates.py \
  --bundle example.tgz --reviews review.json \
  --expected-generation "$EXPECTED_GENERATION" --as-of 2026-12-22
```

작성자와 검토자를 구분합니다. 예외는 사유와 기한을 명시하고 기준일에 유효한지 확인합니다. 영문 예제는 한 단계만 작성했으므로 나머지 기록이 없으면 보류합니다.

종료 코드 0은 `RECORDS_COMPLETE`, 1은 `HOLD`, 2는 잘못된 입력을 뜻합니다. 기록이 완전해도 검토자의 신원과 배포 권한은 별도로 확인합니다.

## 영문 세부 절차와 자료

- [예외 기록 예시](offline-evidence-gates.md#record-an-exception)
