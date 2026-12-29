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
