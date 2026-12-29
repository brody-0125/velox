# 오프라인 차량 구성 카탈로그

[English](vehicle-blueprint.md) / 한국어

합성 차량의 구성 요소, 네트워크와 관측 기능을 기술합니다. [의미 프로필](sdv-observation-profile.ko.md)을 참조하며 실제 배선이나 장치 설정은 정의하지 않습니다.

1. 스키마, 프로필, 숫자 레지스트리와 VSS 버전을 구분합니다.
2. 구성 요소와 네트워크의 참조가 유효한지 확인합니다.
3. 관측 기능의 제공 여부와 이를 뒷받침하는 자료의 상태를 각각 기록합니다. 적용 범위를 모르면 null로 둡니다. 지원 여부를 모르는 항목은 미지원으로 집계하지 않습니다.

```sh
python3 scripts/validate_blueprint.py blueprints/examples/reference-v1.json blueprints/examples/reference-v2.json
python3 -m unittest discover -s scripts/tests -p 'test_blueprint.py' -v
```

검증을 마친 카탈로그로 [구성도](vehicle-blueprint-renderer.ko.md)를 만들거나 [두 버전](vehicle-blueprint-diff.ko.md)을 비교할 수 있습니다.
