# SDV 관측 기능 프로필

[English](sdv-observation-profile.md) / 한국어

[프로필](../canonical_model/observation-profile.v1.json)은 이동, 에너지, 정비, 환경, 플랫폼 상태, 관측 품질의 여섯 영역을 다룹니다. 총 18개 중 8개는 로컬 숫자 신호, 6개는 VSS를 참고한 후보, 4개는 플랫폼 후보입니다.

프로필에서 의미와 단위를 찾은 다음 [숫자 레지스트리](../canonical_model/signals.yaml)에서 구현 여부를 확인합니다. 프로필에 항목을 추가해도 런타임 ID나 실제 차량의 신호 연결이 생기지 않습니다. 실제 제공 여부는 차량 구성별로 검토합니다.

```sh
python3 scripts/validate_observation_profile.py
python3 -m unittest discover -s scripts/tests -p 'test_observation_profile.py' -v
```

프로필, 레지스트리, VSS의 버전을 각각 기록합니다. 값이 없을 때의 표현은 [타입 계약](typed-observation-contract.ko.md)에서 확인합니다.

## 영문 세부 절차와 자료

- [프로필 확장](sdv-observation-profile.md#extend-the-profile)
