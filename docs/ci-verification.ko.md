# 런타임 CI 결과 읽기

[English](ci-verification.md) / 한국어

먼저 [워크플로](../.github/workflows/pr-ci.yml)에서 이벤트 SHA와 실제 `HEAD`를 대조합니다. PR에서는 GitHub가 임시로 만든 병합 커밋을 검사합니다. workspace와 native-zenoh 작업은 부모 커밋이 base와 head 순서로 일치하는지도 검사합니다.

| 작업 | 제한 시간 | 확인 범위 |
| --- | --- | --- |
| workspace | 25분 | 형식, Clippy, Rust와 Python 테스트, 기준 출력, 재생, AOT |
| native-zenoh | 15분 | 지정한 네이티브 라이브러리 빌드와 루프백 |
| offline-image | 35분 | 이미지 구성과 네트워크를 끈 AOT 실행 |
| collector-recovery | 10분 | Collector 중단 후 복구한 배치, 스팬, 중복 재시도 |

이미지 검증 자료는 14일 동안 보관합니다. 이미지 ID와 키 지문은 실행 로그에서 따로 보관합니다.

## 빌드 시간 비교

러너 이미지, Rust 버전, 잠금 파일 해시를 먼저 맞춥니다. `main`에서 검증을 통과한 작업만 sccache 0.12.0 캐시를 저장합니다. `main` 대상 PR은 호환 키가 정확히 맞을 때만 복원합니다. 수동 실행은 기본적으로 캐시를 끕니다. 복원 여부와 실제 컴파일 캐시 적중 횟수를 따로 확인합니다.

## 영문 세부 절차와 자료

- [최초 측정표](ci-verification.md#initial-github-hosted-measurements)
