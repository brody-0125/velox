# 차량 구성 검증 자료와 CI

[English](vehicle-blueprint-evidence.md) / 한국어

대상 리비전에 체크아웃하고 작업 트리에 변경이 없는지 확인합니다. 출력에는 아직 존재하지 않는 경로를 지정합니다.

```sh
python3 scripts/collect_blueprint_evidence.py blueprints/examples/reference-v2.json \
  --baseline blueprints/examples/reference-v1.json \
  --output-dir /tmp/velox-blueprint-evidence --require-checkout
```

`--require-checkout`으로 소스 상태를 확인합니다. 두 구성의 의미 프로필 버전이 다르면 각각 `--profile`과 `--baseline-profile`을 지정합니다. 생성한 다이어그램과 HTML, 영수증을 함께 보관합니다. 기준 구성을 생략하면 비교를 수행하지 않으므로 `comparison.json`이 생기지 않습니다.

영수증은 해당 구성의 산출물을 추적할 때 사용합니다. 실제 장치가 기능을 제공하는지는 별도로 확인합니다.
