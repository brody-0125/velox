# 요구 사항과 검증 결과 추적

[English](requirement-traceability.md) / 한국어

저장소 루트에서 Python 3.11 이상과 Git으로 추적표를 만듭니다.

```sh
python3 scripts/render_requirement_trace.py \
  --inventory release/examples/runtime-requirements.json \
  --expected-sha "$(git rev-parse HEAD)"
```

이 명령만 실행하면 구현 위치는 보이지만 로컬 검증 결과는 미확인으로 남습니다. 검증 자료를 대조하려면 실행 기록에서 확인한 40자리 SHA를 `RUN_SHA`, 내려받은 파일 경로를 `COVERAGE_JSON`, 실행 회차를 구분하는 참조를 `ARCHIVE_REF`로 지정합니다.

```sh
python3 scripts/render_requirement_trace.py \
  --inventory release/examples/runtime-requirements.json \
  --expected-sha "$RUN_SHA" \
  --coverage "$COVERAGE_JSON" \
  --archive-ref "$ARCHIVE_REF" \
  --format markdown
```

`VELOX-REQ` 요구 사항과 `VELOX-EV` 검사를 연결해 읽습니다. 버전 2의 검사 결과를 사용합니다. 과거 실행을 검토할 때는 해당 리비전의 체크아웃을 `--repo`로 지정하고 현재 소스와 섞지 않습니다.

## 영문 세부 절차와 자료

- [변경 검증](requirement-traceability.md#verify-changes)
