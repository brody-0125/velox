# 차량 구성 버전 비교

[English](vehicle-blueprint-diff.md) / 한국어

이전 구성과 새 구성의 순서로 입력합니다. 같은 두 예제에 대해 자동 처리용 JSON과 검토용 Markdown을 각각 만듭니다.

```sh
python3 scripts/compare_blueprints.py \
  blueprints/examples/reference-v1.json \
  blueprints/examples/reference-v2.json \
  --format json --output /tmp/blueprint-diff.json

python3 scripts/compare_blueprints.py \
  blueprints/examples/reference-v1.json \
  blueprints/examples/reference-v2.json \
  --format markdown --output /tmp/blueprint-diff.md
```

먼저 두 구성과 각 프로필의 유효성을 확인합니다. 안정적인 ID로 항목을 연결하고 ID가 달라졌다면 검토를 마친 별칭만 사용합니다. 선언이 사라진 경우와 지원하지 않는다고 명시한 경우를 구분합니다. 실제 차량의 기능 변화는 별도 측정 자료로 확인합니다.

## 영문 세부 절차와 자료

- [별칭 기준](vehicle-blueprint-diff.md#reviewed-aliases)
