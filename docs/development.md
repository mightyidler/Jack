# Windows 개발

메인 창은 Figma JACK V2와 LTAC의 375×500 논리 픽셀을 기준으로 합니다. 미니 패널은 폭 320px이며 입출력 각각 3개 기준 높이는 접으면 406px, 펼치면 546px입니다. 출력 장치 제목은 32px 고정이며 목록과 4px 간격을 둡니다. 입력 목록을 펼쳐도 세 볼륨 막대는 높이 40px, 간격 8px을 유지합니다. 마이크 입력은 좌우 16px 여백에 높이 40px, 간격 8px로 장치를 표시합니다. 출력 장치 시안의 TV 행은 호버 상태입니다. 탭바의 양쪽 여백과 탭 간격은 각각 12px입니다. 두 화면에서 오디오 그룹과 선택된 마이크는 아이콘을 포함한 막대 전체가 하나의 클릭·드래그 영역입니다. 드래그 시작 시 입력 영역을 고정하고 막대의 테두리와 채움만 포인터를 따라 늘어납니다. 이전 WebView의 `fluid-controls.ts`와 `rubber-band.ts`를 기준으로 누름 150ms, 복귀 250ms의 임계 감쇠 스프링을 사용합니다. 시스템의 동작 줄이기를 켜면 탄성을 생략합니다. 휠과 터치패드 스크롤은 페이지 이동에만 사용합니다. LTAC의 GPUI 0.3 헤더 및 글자 흐림 패치를 `vendor/gpui_renderer_d3d11`에서 같이 빌드합니다. LTAC 체크아웃은 필요하지 않습니다.

[수정 목록](checklist.md)에서 최근 확정한 동작과 남은 검증 범위를 확인합니다. 일반 실행에서는 활성 출력의 마스터가 100%로 바뀝니다. 개발 시 실제 시스템 오디오를 변경하지 않도록 아래의 모드를 사용합니다.

메인과 미니 패널은 Windows 11 DWM의 기본 테두리와 둥근 모서리를 사용합니다. 미니 패널의 등장과 퇴장은 각각 185ms, 135ms입니다. `src/motion.rs`의 한 전환 값으로 창 전체의 알파와 LTAC의 가우시안 블러를 제어합니다. Windows의 별도 창 전환을 끄고 정지 상태에서는 블러 처리를 건너뜁니다. 입력 목록을 펼칠 때만 기준점을 유지하면서 창 자체의 높이를 조절합니다. 입력과 출력을 모두 포함한 현재 패널 높이가 모니터 작업 영역을 넘어설 때만 스크롤을 연결합니다. 트레이 우클릭 메뉴만 별도 창 영역을 설정합니다.

앱 행, 마이크 목록, 언어·테마 선택지, 미니 패널의 장치와 볼륨 행은 `ROW_GAP` 8px을 공유합니다. 앱 행 높이는 40px이며 드래그 기준점 간격은 48px입니다. 미니 패널 입력 목록의 구분선은 간격 안에 그립니다. 메인 출력 목록의 간격은 4px입니다.

홈 탭은 LTAC의 350ms 슬라이드 곡선과 30% 배경 이동을 사용합니다. 설정과 언어·테마 사이에서는 각 페이지의 헤더와 본문을 한 레이어에 두고 함께 이동하고 흐려지도록 합니다. 탭과 구분선의 세로 위치는 변하지 않습니다. 최소화와 닫기 버튼은 전환 밖에 한 번만 그립니다.

입력과 출력 장치명은 양쪽 화면에서 `src/devices.rs`의 같은 규칙으로 줄입니다. Windows 장치 ID와 원래 이름을 유지하고 목록이 변경될 때 표시 이름을 다시 계산합니다. 같은 방향에 같은 이름의 장치가 여러 개 있으면 ID 순서로 번호를 붙입니다.

## 환경과 빌드

Windows 11 x64, PowerShell 7, rustup, Visual Studio C++ x64 빌드 도구, Windows SDK의 rc.exe 및 fxc.exe, NSIS 3을 준비합니다. 로컬 검증 환경은 Rust 1.101.0, MSVC 14.44, SDK 10.0.26100, NSIS 3.11입니다. GPUI 0.3의 D3D11 셰이더를 빌드 시 컴파일합니다. SDK의 x64 경로가 여러 개면 GPUI_FXC_PATH로 선택합니다.

저장소 루트에서 x64 Developer PowerShell로 실행합니다. rust-toolchain.toml이 툴체인과 rustfmt, clippy를 지정합니다.

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$env:GPUI_FXC_PATH = (Get-Command fxc.exe).Source
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked --workspace
cargo build --locked --release --workspace
.\tools\notices.ps1
New-Item -ItemType Directory -Force artifacts | Out-Null
makensis.exe /INPUTCHARSET UTF8 installer/Jack.nsi
.\tools\check-icons.ps1
Get-FileHash target/release/JACK.exe,target/release/JACKUpdate.exe,artifacts/JACK-1.0.0-x64-Setup.exe
```

실행 파일에는 폰트·벡터 아이콘·로고를 포함합니다. CRT는 정적 링크합니다. NSIS는 현재 사용자용 설치 프로그램을 만듭니다. 설치와 제거를 시작하면 `installer/CloseJack.nsh`가 설치 경로와 일치하는 JACK에 `WM_CLOSE`를 보내고 정상 종료까지 최대 10초간 기다립니다. 종료를 확인하지 못하면 파일 교체 전에 중단합니다. 설치 폴더, 실행 이름, HKCU 제거 키와 로그인 실행 값은 JACK 전용입니다. 패키지 버전을 바꾸면 Cargo.toml, Cargo.lock, 설치 스크립트와 검증 스크립트의 파일명도 맞춥니다. 이 절차는 로컬 패키지만 생성합니다. 개인 키를 사용하거나 릴리스를 게시하지 않습니다.

## 업데이트

- `installer/Update-JACK.ps1`이 설치 사용자 전용 Windows 예약 작업을 등록합니다. 설치 및 로그인 후 1분과 6시간 주기로 확인합니다. 설정의 수동 확인도 같은 작업을 실행합니다. 작업은 Windows GUI 실행 파일 `JACKUpdate.exe`를 호출합니다. 이 프로그램은 `CREATE_NO_WINDOW`로 설치 폴더의 업데이트 스크립트를 실행하고 종료 코드를 전달합니다. 사용자 쓰기 가능 폴더이므로 SYSTEM이나 관리자 권한을 사용하지 않습니다.
- `src/updater.rs`의 `--stage-update` 경로는 단일 인스턴스 처리와 오디오 초기화 전에 실행됩니다. 설치 위치와 실행 ID를 확인한 뒤 `installer/release.json`의 기존 JACK 주소와 공개 키로 검증합니다. 데모, 관찰 모드, 설치 경로 외부에서는 설치하지 않습니다.
- 새 버전의 `latest.json`은 `version`, `platforms.windows-x86_64.url`, `platforms.windows-x86_64.signature`를 포함해야 합니다. `mightyidler/Jack`의 `v{version}` 태그에 올릴 파일은 `JACK-{version}-x64-Setup.exe`입니다. 최종 파일명으로 서명하고, 서명의 신뢰된 주석에 `file:{파일명}`을 포함해야 합니다. 서명 필드는 기존 JACK과 같은 Base64 Minisign 형식입니다. 버전, 주소, 파일명 또는 서명 검증에 실패하면 설치하지 않습니다.
- `cargo test --locked --workspace check_published_signature -- --ignored`로 게시된 설치 파일을 메모리에서 검증합니다. 파일을 실행하지 않습니다. `tools/install-check.ps1`은 기존 설치와 실행 중인 JACK이 없는 환경에서만 사용합니다.

## 앱 아이콘

`assets/JACK.png`는 제공받은 2048×2048 RGBA 원본입니다. 원본을 변경한 경우에만 `tools/icons.ps1`로 256px 헤더용 `logo.png`와 16~256px 17종을 담은 `icon.ico`를 다시 만듭니다. 헤더 로고는 28 논리 픽셀입니다. `src/program_icons.rs`에서 모니터 배율에 해당하는 물리 크기로 Lanczos3 리샘플링한 후 캐시합니다. 메인 창은 빌드 시 Pretendard의 자간을 조정한 JACK UI(−1%)와 JACK Compact(−2%)를 사용합니다. 미니 패널의 장치명, 볼륨, 입력 장치 머리글은 JACK Compact를 사용합니다. 트레이와 창은 Windows의 DPI별 아이콘 크기를 사용합니다. NSIS 설치·제거 아이콘과 시작 메뉴 바로가기도 같은 리소스를 사용합니다.

`tools/check-icons.ps1`은 프로그램을 실행하지 않고 ICO의 크기와 투명도, 빌드한 앱 두 개와 설치 파일의 Windows 아이콘 리소스, 앱 안의 헤더 PNG를 대조합니다.

## 개발 실행

```powershell
.\target\debug\JACK.exe --demo
.\target\debug\JACK.exe --demo --quit
.\target\release\JACK.exe --observe --tray
.\target\release\JACK.exe --observe --panel
.\target\release\JACK.exe --observe --quit
```

- `--demo`는 고정 데이터와 메모리 설정을 사용합니다. `--en`, `--dpi=120` 등으로 모의 화면을 재현합니다. 별도 인스턴스이므로 종료 시에도 `--demo`를 붙입니다.
- `--observe`는 별도 인스턴스에서 실제 장치·세션을 읽습니다. 시스템 오디오, 로그인 항목과 프로필을 쓰지 않고 전역 단축키도 등록하지 않습니다. 종료 시 `--observe --quit`을 사용합니다.
- `tools/measure.ps1`은 기본적으로 읽기 전용 트레이 대기 상태를 60초 측정합니다. `--observe --tray`와 `JACK_METRICS`를 함께 사용하면 트레이 아이콘을 숨김 상태로 등록합니다. 전역 단축키를 등록하거나 패널을 열지 않습니다. `-IncludePanel`을 지정하면 패널을 열고 닫는 검사까지 이어집니다. `-PanelOnly`는 패널만 검사합니다. 패널 검사, 데모 및 설치 검사는 창을 띄우고 포커스를 바꿉니다.
- `JACK_METRICS`가 파일 경로이면 [오디오 요청별 처리 시간](audio-responsiveness.md)과 창 표시 시간을 기록합니다. 화면 픽셀의 실제 표시 시각이나 재생 지연을 측정하지 않습니다.

## 구현 위치

- `src/main.rs`는 트레이 시작 시 GPUI 생성을 미룹니다. 창이 모두 닫히고 2초 지나면 headless 전환을 요청합니다. `src/native.rs`에서 단일 인스턴스, 트레이, 전역 단축키, DWM, 모니터 작업 영역을 다룹니다.
- `src/view.rs`는 뷰 상태, GPUI의 캐시된 앱 행과 원본 SVG를 관리합니다. `src/feedback.rs`는 누름과 호버, `src/pages.rs`는 메인 탭, 설정과 하위 화면, `src/surfaces.rs`는 스크롤바와 오류 메시지, `src/apps.rs`는 앱 이동, `src/devices.rs`는 출력과 입력 선택을 처리합니다. `src/motion.rs`는 볼륨 채움의 임계 감쇠 스프링, 펼침과 재배치 보간을 담당합니다. LTAC과 동일하게 `inactive_frame_interval`은 `None`으로 설정합니다. 정지 시 다음 프레임을 요청하지 않습니다.
- `src/device_face.rs`는 미니 패널의 출력 선택이 바뀌는 동안 고정된 행의 아이콘과 마이크 조작 중 임시 백분율을 최대 2px 흐림으로 전환합니다. 기본 글꼴과 SVG는 `tiny-skia` 마스크에, 대체 글꼴은 GPUI의 플랫폼 텍스트 시스템으로 같은 위치에 합성합니다. 전환이 끝나면 GPUI의 일반 텍스트와 SVG로 돌아갑니다. `src/motion.rs`에서 선택 배경과 입력 목록 높이는 250ms, 체크 표시의 등장과 퇴장은 각각 250ms와 150ms로 처리합니다.
- `src/shortcut.rs`는 지정 중인 창에서만 키를 기록합니다. Pause는 첫 키 누름으로, 그 외 조합은 첫 키를 떼면 확정합니다. 일반 키 하나와 선택적 보조키는 LTAC처럼 트레이 스레드에 RegisterHotKey와 MOD_NOREPEAT로 등록합니다. WM_HOTKEY의 ID, 보조키, 가상 키를 모두 확인합니다. 일반 키가 여러 개이거나 보조키만 있거나 단독 Scroll Lock이면 Raw Input에서 지정한 키의 눌림과 해제만 추적합니다. 이 경로는 Windows의 독점 단축키 예약 기능을 사용하지 않아 다른 앱의 같은 조합을 차단하지 않습니다. 스위치를 끄면 단축키를 해제하고 기존 지정값을 보존합니다.
- 스크롤 등 이벤트 처리 중에는 `cx.notify()`로 갱신합니다. `request_animation_frame()`은 GPUI 0.3.0에서 현재 렌더 중인 뷰를 요구합니다.
- `src/popup.rs`는 트레이 아이콘과 단축키의 기준 위치를 구분합니다. GPUI 창을 숨긴 채 만든 뒤 Win32에서 위치와 포커스를 적용합니다. 같은 팝업에서 GPUI activate를 다시 호출하면 최초 생성 좌표로 되돌아갑니다. `src/quick.rs`는 출력 목록, 그룹 슬라이더, 접을 수 있는 입력 목록을 한 화면에 그립니다. 트레이 오른쪽 클릭 메뉴는 별도입니다.
- `src/worker.rs`는 COM과 설정 작업을 UI에서 분리합니다. 같은 장치·그룹의 연속 볼륨 명령을 합치고 300ms 단위로 설정을 저장합니다. 저장 실패 시 10초 뒤 최신 값으로 재시도하며 종료 직전에는 남은 변경을 즉시 기록합니다. 손상된 설정 파일은 덮어쓰지 않습니다. 평소 복구 확인은 180초, 세션 읽기·적용 실패나 식별 보류 시 8초입니다.
- 설정의 언어와 테마는 하위 화면에서 즉시 반영하고 프로필에 저장합니다. 변경 시 오디오 세션에 값을 다시 쓰지 않습니다. 로그인 스위치는 현재 사용자 Run 키의 JACK 값을 사용합니다. 이전 경로의 `JACK.exe --tray`도 식별하며, 다시 켜면 현재 실행 파일 경로를 기록합니다.
- `audio/src/monitor.rs`는 MTA에서 이벤트를 등록·해제하고 세션 쓰기 결과를 확인합니다. 식별자 캐시는 256개, 아이콘 캐시는 96개입니다. 기본 역할 변경용 비공개 ABI는 `policy.rs`에 한정합니다. 변경 전 세 역할을 읽을 수 없으면 중단하고, 부분 실패 중 외부에서 바뀐 역할은 유지합니다.
- `audio/src/classification.rs`가 표시 이름, 실행 파일명, 패키지 이름을 비교합니다. 세션별로 분류 결과를 보관하고 이름이 바뀌면 다시 계산합니다. `audio/src/lib.rs`에서 저장값이 없는 그룹만 100%로 채웁니다. `game`, `chat`, `media`만 유효합니다. `IsSystemSoundsSession`이 `S_OK`인 경우에만 시스템 소리로 처리합니다. 식별을 기다리는 세션은 게이밍에 포함하고 임시 식별자를 앱 배정이나 순서에 저장하지 않습니다. JACK이 설정한 음소거만 해제합니다. 다른 출력에서 재생 중인 세션을 강제로 옮기지 않습니다.

[테스트와 측정 절차](verification.md)
