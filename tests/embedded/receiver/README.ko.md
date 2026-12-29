# Velox 호스트 수신기

[English](README.md) / 한국어

Velox #79의 ff299e45605dbe08153217abd6a33eb042ef3112 커밋을 별도 경로에 체크아웃한다.
새 출력 경로로 `bash tests/embedded/receiver/build.sh /path/to/checkout /tmp/receiver`를
실행하고 `python3 tests/embedded/receiver/host.py /tmp/receiver`로 검증한다.

임시 사본에 테스트 모듈만 추가한다. 내부 타입을 공개하지 않고 같은 수신기 인스턴스에서
전달과 시계 이벤트를 순서대로 처리한다. 종료 시 모든 판정을 일괄 재생과 대조하고 주요 상태를
독립된 기대값과 비교한다. 종료 표식과 정상 종료를 확인하기 전의 행은 잠정 결과다.
기존 런타임에는 게시하지 않으며 원래 체크아웃도 변경하지 않는다. 공통 수신기가 main에
병합되면 고정 커밋을 재검토한다.
