# 차량 구성도 만들기

[English](vehicle-blueprint-renderer.md) / 한국어

저장소 루트에서 Python 표준 라이브러리만으로 SVG와 같은 내용을 담은 HTML을 만듭니다. 각 출력 디렉터리는 아직 존재하지 않아야 합니다.

```sh
python3 scripts/render_blueprint.py blueprints/examples/reference-v1.json --output-dir /tmp/velox-blueprint-v1
python3 scripts/render_blueprint.py blueprints/examples/reference-v2.json --output-dir /tmp/velox-blueprint-v2
```

먼저 HTML에서 구성 요소 이름과 관측 기능을 확인하고 SVG에서 논리적 연결을 살펴봅니다. `--layout`으로 표시 순서를 지정할 수 있습니다. 배치가 달라졌다고 구성의 의미가 바뀌지는 않습니다. 버전 간 차이는 [구성 비교](vehicle-blueprint-diff.ko.md)로 확인합니다.

## 영문 세부 절차와 자료

- [표시 순서](vehicle-blueprint-renderer.md#optional-presentation-order)
