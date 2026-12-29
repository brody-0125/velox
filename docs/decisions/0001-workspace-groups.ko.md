# 0001 패키지를 책임에 따라 배치하고 Cargo 이름 유지

[English](0001-workspace-groups.md) / 한국어

상태는 Accepted입니다. [PR #72](https://github.com/brody-0125/velox/pull/72)가 병합된 뒤에 기록했습니다.

기존에는 모든 패키지가 `crates/` 바로 아래에 있었습니다. 이제 signals, runtime, observability, delivery, platform 디렉터리에 책임별로 배치합니다. 각 디렉터리는 파일을 묶는 역할만 합니다. Cargo 패키지, 바이너리 이름과 Rust 가져오기 경로는 유지합니다.

파일을 직접 참조하는 빌드 스크립트와 매니페스트는 [새 경로](../package-layout.ko.md)를 사용합니다. 소스 경로가 달라지면 이미지 구성 목록의 해시도 달라질 수 있습니다. 패키지 이름과 의존 관계를 [설계 기준](../design/README.ko.md)과 대조하고 재생 결과를 검사합니다. 당시 검토한 대안은 기록으로 확인할 수 있는 범위에서만 설명합니다.
