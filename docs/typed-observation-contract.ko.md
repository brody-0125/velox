# 타입이 있는 관측값 계약

[English](typed-observation-contract.md) / 한국어

[버전 2 예제](../examples/typed-observations.v2.jsonl)는 숫자만으로 구분하기 어려운 값과 상태를 표현합니다. 각 행은 `schema_version`, `key`, `state`, `value` 네 필드로 구성합니다.

| 상태 | 값 처리 |
| --- | --- |
| present | 선언한 타입의 값을 제공합니다. 0과 false도 유효한 값입니다. |
| missing | 제공할 값이 없어 null로 둡니다. |
| invalid | 검사에 실패해 null로 둡니다. |
| stale | 만료돼 null로 둡니다. |
| unsupported | 해당 기능을 지원하지 않아 null로 둡니다. |

64비트 정수는 십진 문자열로 표현합니다. 다음 명령으로 예제 11개를 확인합니다.

```sh
python3 scripts/validate_typed_observation.py
python3 -m unittest discover -s scripts/tests -p 'test_typed_observation.py' -v
```

이 계약은 독립적인 합성 예제입니다. 기존 v1 프레임과 숫자 ID는 유지합니다.
