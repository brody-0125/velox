# 관측성 설계 기준

[English](observability.md) / 한국어

[설계 기준](README.ko.md) / [패키지 배치](../package-layout.ko.md)

[ADR 0003](../decisions/0003-sampling.ko.md)에 따라 런타임과 exporter가 metrics-ns의 표본 선택 코드를 공유합니다. 격리, 롤백 방지 실패, 프레임 손실, 대체 저장소 사용, 스팬 오류, 시각 미신뢰 순으로 첫 사유를 선택합니다. 즉시 처리해도 시각을 신뢰할 수 없으면 로컬에만 기록합니다.

기본 재생에서는 표본 선택 결과를 집계하고 `remote_exported=false`로 남깁니다. `MetricsExporter::tick`은 히스토그램과 손실 증가량, 제한된 수의 트레이스를 모아 스풀에 씁니다. 실패하면 같은 인스턴스가 한 구간을 메모리에 보관합니다. 프로세스가 종료되면 이 구간의 복구를 보장할 수 없습니다.

`OtlpExportPipeline`은 표본 선택, 전송 정책 검사와 압축을 담당합니다. 호출자가 전송 결과와 [영수증](delivery.ko.md)을 처리합니다. SPSC 링은 단계에 16비트, 시간 차이에 48비트를 사용합니다. 링이 가득 찬 경우와 시간 차이가 너무 큰 경우에 같은 손실 카운터를 올리므로 횟수만으로 원인을 구분할 수 없습니다.

## 불변 조건과 회귀 테스트

| ID | 보장할 동작 | 테스트 |
| --- | --- | --- |
| OBS-01 | 링이 가득 차거나 시간 차이가 표현 범위를 넘으면 기존 기록을 보존하고 새 입력을 거부합니다. | [`full_and_wrap`](../../crates/observability/velox-metrics-ns/src/trace_ring.rs) |
| OBS-02 | 같은 트레이스와 비율에는 같은 일반 표본 선택 결과를 냅니다. 예외 입력은 이 절차를 건너뛸 수 있습니다. | [`deterministic_sampling_and_anomalies`](../../crates/observability/velox-metrics-ns/src/sampling.rs) |
| OBS-03 | 스풀 쓰기에 실패하면 같은 인스턴스가 해당 구간을 다시 시도할 수 있도록 남깁니다. | [`failed_spool_write_retains_interval_for_retry`](../../crates/observability/velox-metrics-exporter/src/lib.rs) |
| OBS-04 | 시각을 신뢰할 수 없는 이상 관측값은 로컬에만 둡니다. | [`anomaly_bypass_batch_and_untrusted_local`](../../crates/observability/velox-metrics-exporter/src/export_pipeline.rs) |
| OBS-05 | 일부를 거부한 응답으로 전체 내보내기를 확정하지 않습니다. | [`actual_http_json_and_partial_rejection`](../../crates/observability/velox-metrics-exporter/src/http_sink.rs) |
