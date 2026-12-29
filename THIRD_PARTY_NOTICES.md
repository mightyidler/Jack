# 외부 소프트웨어 고지

JACK의 [소스 라이선스](LICENSE)는 GPL-3.0입니다. 설치 폴더에도 같은 이름으로 제공합니다.

- [Bald](https://github.com/mightyidler/Bald)에서 유래한 JACK의 UI 조작 아이콘 및 관련 코드에 GPL-3.0이 적용됩니다. 앱 로고와 Windows용 앱 아이콘은 별도로 제공된 `JACK.png`에서 변환했습니다.
- [Pretendard Variable](https://github.com/orioncactus/pretendard)은 Copyright (c) 2021, Kil Hyung-jin, SIL Open Font License 1.1입니다. 원본과 메인 창용으로 자간을 변경한 JACK UI, JACK Compact를 실행 파일에 포함합니다. [OFL.txt](assets/OFL.txt)를 함께 배포합니다.
- Figma Simple Design System 아이콘 및 수정본에는 Copyright (c) 2024 Figma, MIT가 적용됩니다. [LICENSE-sds.txt](assets/LICENSE-sds.txt)를 함께 배포합니다.
- Windows 정책 인터페이스의 메서드 순서는 기존 JACK의 구현과 [EarTrumpet의 해당 리비전](https://github.com/File-New-Project/EarTrumpet/tree/48e8958809ac736efdf6878656ab2c66ce323b7c)을 참고했습니다.
- [GPUI Direct3D 11 렌더러](vendor/gpui_renderer_d3d11/README.md)는 Apache-2.0의 gpui_renderer_d3d11 0.3.0에 LTAC의 배경·글자 흐림 패치를 적용한 버전입니다.
- Rust 패키지의 버전은 [Cargo.lock](Cargo.lock)에 고정합니다. [Windows 대상 의존성 목록 및 라이선스](THIRD_PARTY_LICENSES.txt)는 빌드 도구 및 개발용 의존성도 포함합니다. 설치 패키지의 동일 파일을 참조하세요.
