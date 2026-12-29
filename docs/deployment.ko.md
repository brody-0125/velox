# 로컬 실행 환경 선택

[English](deployment.md) / 한국어

네이티브 Linux에서는 [기본 재생](../README.ko.md)을 먼저 실행합니다. systemd 예시는 `/usr/local/bin/velox-runtime`을 사용하는 일회성 작업입니다. 입력과 출력 경로에 필요한 권한을 확인합니다.

컨테이너에서는 `localhost/velox-runtime:0.1.0` 이미지를 사용합니다. 네트워크를 끄고 UID 10001이 쓸 수 있는 새 출력 공간을 준비합니다. 이전 볼륨의 데이터는 자동으로 옮겨지지 않습니다.

```bash
docker build -t localhost/velox-runtime:0.1.0 .
docker run --rm --network=none --cap-drop=ALL --read-only \
  --security-opt=no-new-privileges \
  -v velox-runtime-data:/data localhost/velox-runtime:0.1.0 /data/run
```

Ankaios 예시의 `local_runtime` 설정과 선택적 OpenTelemetry 수집기는 별도로 확인합니다. 호스트에서 재생에 성공해도 대상 기기의 자원 한도나 오케스트레이션 환경에서의 복구 동작은 따로 검증해야 합니다.
