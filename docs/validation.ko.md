# 검증과 벤치마크 해석

[English](validation.md) / 한국어

저장소 루트에서 기본 테스트를 실행합니다.

```bash
cargo fetch --locked
cargo test --locked --offline --workspace
python3 -m unittest discover -s scripts/tests -v
```

네이티브 Zenoh와 AOT 전용 경로는 빌드 기능이 달라 각각 집계합니다. 생략한 테스트를 기본 통과 수에 넣지 않습니다. 현재 작업 구성은 [CI 안내](ci-verification.ko.md)에서, 과거 결과는 영문 문서에서 실행 커밋별로 확인합니다.

## 초기 실험에서 확인한 점

- 용량 256인 링에 독자가 멈춘 동안 10,000개를 게시하면 9,744개가 밀려납니다. 이 수치는 손실 집계가 맞는지 보여 줍니다.
- Zstd 레벨 1에서 사전을 사용하자 출력이 101,111바이트에서 80,701바이트로 약 20.2% 줄었습니다. 레벨 2와 3에서는 사전을 사용할 때 압축 시간이 늘었습니다.

입력과 CPU, 컴파일 옵션이 다르면 결과를 직접 비교하기 어렵습니다. 호스트의 합성 실험 수치를 실제 차량이나 ARM64 대상의 성능 기준으로 사용하지 않습니다.

## 영문 세부 절차와 자료

- [빌드별 명령](validation.md#reproduce-the-tests)
- [최초 측정](validation.md#microbenchmark)
- [압축 결과](validation.md#zstd-dictionary-experiment)

## 재생 성능 비교

Linux에서 신뢰하는 두 체크아웃을 준비하고 `python3 scripts/compare_replay.py BASE_CHECKOUT CANDIDATE_CHECKOUT`을 실행합니다. PR 본문에 `[compare-replay]`를 넣으면 다음 PR 빌드에서 기준과 병합 후보를 비교합니다.

한 러너에서 릴리스 빌드 두 개로 128개 프레임을 재생합니다. 측정용 입력에서만 100 ms TTL을 60초로 늘립니다. 부팅 시각과 경과 시간, 히스토그램 구간을 제외하고 순서, 값, 점수, 상태와 집계 결과를 대조합니다. 실행 순서를 번갈아 바꾸며 두 쌍을 예열한 뒤 20쌍의 중앙값, p95와 쌍별 변화율의 중앙값을 확인합니다. 시간에는 프로세스 시작, Wasm 컴파일과 로컬 쓰기가 포함됩니다. 디스크와 러너 부하에 따라 결과가 달라질 수 있습니다.

여러 PR을 순서대로 적용할 때는 `[compare-design-baseline]`도 넣어 [설계 기준 시점](design/README.ko.md)과 누적 결과를 비교합니다. 로컬에서는 해당 체크아웃을 세 번째 인수로 지정합니다. 같은 후보 바이너리를 사용해 실행 시간을 새로 측정합니다.
