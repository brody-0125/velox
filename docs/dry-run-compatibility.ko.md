# 업데이트와 롤백 호환성 사전 검사

[English](dry-run-compatibility.md) / 한국어

예상 환경과 신뢰할 키, 검증 시각을 정합니다. 대상 버전과 롤백 버전 각각에 대해 런타임, 진단, 신호 스키마 참조를 대조합니다. 업데이트가 가능해도 롤백 버전이 현재 데이터를 읽을 수 없다면 검사를 중단합니다.

```sh
cargo test --locked -p velox-ota-audit compatibility_report::
```

결과를 검토할 때 양쪽 참조와 오류 사유를 함께 보관합니다. 이 검사는 선언한 메타데이터만 확인합니다. 실제 이미지 바이트와 하드웨어 동작은 [이미지 검증](image-evidence.ko.md)과 대상 시험에서 확인합니다.
