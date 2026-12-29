# 로컬 감사 기록 검증

[English](local-audit-segments.md) / 한국어

Python 3.11 이상과 Linux에서 합성 JSONL만 사용합니다. 각 행을 LF로 끝내고 이벤트와 결과를 기록합니다. 생성할 때 받은 마지막 해시는 검증 대상과 별도로 보관합니다.

```sh
work=$(mktemp -d)
printf '%s\n' '{"event":"egress_denied","outcome":"blocked","detail":"synthetic"}' \
  > "$work/observations.jsonl"
python3 scripts/local_audit_segment.py seal \
  "$work/observations.jsonl" "$work/audit.jsonl" > "$work/receipt.json"
head=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["head"])' \
  "$work/receipt.json")
python3 scripts/local_audit_segment.py verify "$work/audit.jsonl" \
  --expected-head "$head" --root .
```

`--root`를 지정하면 메타데이터의 누락과 변경도 확인합니다.

| 종료 코드 | 의미 |
| --- | --- |
| 0 | 예상 해시가 일치하고 요청한 메타데이터 검사도 통과했습니다. |
| 1 | 기록이 불완전하거나 요청한 메타데이터가 누락 또는 변경됐습니다. |
| 2 | 입력, 봉인 정보, 예상 해시 또는 파일 읽기에 문제가 있습니다. |

생성 영수증만으로 검증을 마칠 수 없습니다. 한 구간의 해시로 작성자 신원이나 재시작 전후의 연속성을 확인할 수 없습니다.
