# Sealed v1 검증

[English](replay-verification.md)

기본 입력 네 건과 입력을 그대로 반환하는 규칙은 `python3 scripts/verify_replay_outputs.py --example OUTPUT`으로 검증한다. 옵션을 생략하면 기본 레지스트리와 매핑을 사용한 관측기 결과의 일관성을 확인한다. 결과 파일만으로 원본 입력, 사용자 규칙의 정답, 영속 저장 여부를 확인할 수는 없다.

진단·스풀·센티널은 원본 순번을 모두 보존한다. VSS는 매핑된 101과 102의 원래 순번만 유지한다. 사용할 수 없는 값도 매핑 대상이면 null 행을 남긴다. 매핑 대상이 없으면 빈 파일을 허용한다. 독자별 실행 시각 차이로 만료 여부가 달라질 수 있다. 원래 값을 알 수 있을 때 변환을 검증한다. VSS 행만으로는 평가 시점의 경과 시간을 알 수 없다.

`verified`는 검사한 계약을 충족했다는 뜻이다. 규칙이 실패했는지는 `degraded`와 `fallbacks`를 확인한다. 대체 경로에서는 정상 측정값에도 점수를 노출하지 않는다. 불변 스냅샷에서 링 유실은 허용하지 않는다. `python3 -m unittest discover -s scripts/tests -p test_sealed_contract.py`로 매핑 조합과 오류 사례를 검증한다.
