# 진단 JSONL 호환성

[English](diag-compatibility.md) / 한국어

먼저 생산자와 독자의 선언을 비교합니다. 같은 주 버전에서는 필수 필드와 타입을 유지합니다. 기존 선택 필드를 삭제하거나 타입을 바꿀 수 없습니다. 부 버전을 올릴 때 새 선택 필드를 추가할 수 있습니다.

```sh
python3 scripts/check_diag_compat.py compare OLD_MANIFEST.json NEW_MANIFEST.json
```

[기본 재생](../README.ko.md) 후 첫 번째 인수에 생산자 선언을, 두 번째에 독자 선언을 넣어 실제 출력을 읽습니다.

```sh
python3 scripts/check_diag_compat.py read \
  contracts/local-diag-observation.v1.json \
  contracts/local-diag-observation.v1.json \
  ./replay-output/diag.jsonl
```

종료 코드 0은 검사 성공, 2는 스키마나 입력 거부, 3은 스키마가 맞지만 시간 또는 등급에 추가 근거가 필요한 경우입니다. 이 검사로 소비자의 운용 적합성을 승인할 수 없으므로 `consumer_qualified`는 항상 false입니다.
