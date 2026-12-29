# 오프라인 이미지의 서명 자료 검증

[English](image-evidence.md) / 한국어

`offline-image` 작업은 이벤트 커밋에서 Linux amd64 이미지 하나를 빌드합니다. 같은 소스라도 CPU 기능에 따라 결과가 달라질 수 있으므로 AOT 예제는 대상 아키텍처를 고정하고 모듈, 매니페스트, 서명과 공개 키의 [해시](../deploy/container/replay-aot.sha256)를 대조합니다.

1. 실행 로그에서 이미지 ID, 커밋과 서명 키 지문을 별도로 보관합니다.
2. 자료에서 SPDX 2.3 목록, 컴파일러 보고서, 재생 결과와 서명한 진술을 찾습니다.
3. 영문 검증 명령에 별도로 보관한 값을 사용합니다. 자료에 동봉한 키만 신뢰하면 자료 전체가 바뀌었는지 확인하기 어렵습니다.

이 결과는 검증한 이미지 한 개에만 적용합니다. 별도 검토가 끝날 때까지 출시 판정은 `HOLD`입니다.

## 영문 세부 절차와 자료

- [이미지 재현](image-evidence.md#reproduce-one-image)
- [독립 검증](image-evidence.md#verify-the-artifact-independently)
