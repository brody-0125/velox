# 관측 데이터와 검증 자료의 계약

[English](contracts.md) / 한국어

## 입력과 품질

재생 입력에서 `signal_id`는 0보다 큰 32비트 부호 없는 정수이고 값은 숫자여야 합니다. 형식이 잘못된 행이 있으면 앞의 정상 행도 게시하지 않습니다. 형식이 맞아도 등록 범위를 벗어난 값은 품질을 낮춰 게시합니다.

| 품질 코드 | 독자가 적용할 규칙 |
| --- | --- |
| 0 | 범위와 유효 시간을 확인한 뒤 값을 사용합니다. |
| 1 | 만료 상태를 유지합니다. |
| 2 | 유효하지 않은 값으로 처리합니다. |

다음 명령으로 레지스트리를 검사하고 생성한 모델의 해시를 확인합니다.

```bash
cargo run --locked --offline -p velox-canonical-validate --bin canonical_validate -- canonical_model/signals.yaml ./canonical-output
(cd canonical-output && sha256sum -c canonical-model.sha256)
```

## 계약을 적용하는 위치

레지스트리와 매핑 YAML은 각각 UTF-8, 최대 1 MiB, 깊이 32까지 허용합니다. VSS 4.2 변환은 등록한 두 경로에만 읽기 전용으로 적용합니다. [바퀴 속도](local-wheel-signal-catalog.ko.md)를 추가해도 VSS 경로가 자동으로 생기지 않습니다.

이벤트 구조를 검사한 뒤에도 [외부 전송 조건](guarded-egress.ko.md)을 확인해야 합니다. 오프라인 배포 자료는 별도의 [호환성 검사](dry-run-compatibility.ko.md)를 거칩니다.
