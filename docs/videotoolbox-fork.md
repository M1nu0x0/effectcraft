# `videotoolbox` 포크 브랜치

업스트림 릴리즈에 하드웨어 가속(macOS는 VideoToolbox, Windows는 NVENC와 Media Foundation)을 얹은 개인 사용 포크입니다. 공식 릴리즈에 하드웨어 가속이 들어올 때까지 씁니다. 릴리즈 반영, 설치, 실험 절차는 ArtCraft 워크스페이스의 `AGENTS.md`에 있습니다.

## 디코딩 경로

`v0.25.0`부터 업스트림은 MP4·MKV 등의 영상을 `craft_video::TrackDecoder`로 디코딩합니다(`crates/media/src/craft_source.rs`). `filmcraft_codecs`는 `craft_source`가 받지 않는 파일의 fallback으로만 남았고, `filmcraft_platform::register()`가 등록하는 하드웨어 디코더는 그 fallback에서만 쓰입니다.

| 구간 | 코드 | 받는 작업 |
| - | - | - |
| 주 경로 | `crates/media/src/hardware.rs`의 `TrackDecoder`. `craft_source.rs`는 import 한 줄만 바꿉니다 | `avcC`·`hvcC`가 있는 H.264·HEVC 트랙. `filmcraft_platform::videotoolbox_factory`(Windows는 `media_foundation_factory`)가 만드는 디코더를 씁니다 |
| fallback 경로 | `register_hardware_decoders` → `filmcraft_platform::register()` | `craft_source`가 받지 않아 `filmcraft_codecs`로 여는 파일 |

- 하드웨어가 거절한 트랙과 그 밖의 코덱은 공식 빌드와 같은 `craft_video::TrackDecoder`로 디코딩합니다.
- 디코딩 도중 하드웨어가 실패하면 FilmCraft의 `HybridDecoder`가 FilmCraft 소프트웨어 디코더로 넘깁니다. 이 디코더도 `craft_video`의 H.264·HEVC 디코더를 씁니다.
- 색 태그와 SAR은 소프트웨어 디코더처럼 SPS의 VUI에서 읽습니다. 레코드의 첫 SPS만 읽으므로, 스트림 중간에 VUI가 다른 SPS로 바뀌면 첫 SPS 값이 남습니다.
- `cargo test -p effectcraft-media --lib hardware`가 VideoToolbox 출력과 소프트웨어 출력을 샘플 단위로 비교합니다. 하드웨어 디코더가 없는 머신에서는 비교 없이 끝납니다.

## Windows

2026-11-08에 같은 브랜치에 넣었습니다. Mac에서는 `cargo check --target x86_64-pc-windows-msvc`까지 확인했고, 같은 날 Windows에서 빌드하고 실행했습니다. 코드 수정은 필요 없었습니다. 결과는 [Windows에서 확인한 것](#windows에서-확인한-것)에 있습니다.

| 구간 | 코드 | 받는 작업 |
| - | - | - |
| 인코딩 | `crates/export/src/hardware_windows.rs` → `filmcraft_platform::nvenc` | NVIDIA GPU와 드라이버가 있을 때 H.264 High, HEVC Main(8비트, BT.709, 비트레이트 모드) |
| 디코딩 | [디코딩 경로](#디코딩-경로)와 같습니다. `media_foundation_factory`를 씁니다 | Media Foundation(D3D11/DXVA)이 받는 스트림 |

- 소프트웨어로 넘기는 작업은 HEVC Main 10, 품질 모드, BT.709가 아닌 출력 색공간, 홀수 크기, NVENC가 세션을 열지 못한 경우입니다. `NVENC declined`가 `warn` 로그로 남습니다.
- B-프레임은 쓰지 않습니다. pts와 dts가 같아 편집 목록이 필요 없습니다.
- 상한 비트레이트는 목표의 1.5배입니다. 소프트웨어 H.264(`H264::new`)와 FilmCraft NVENC 기본값이 같은 값입니다. macOS의 6배(`RATE_CEILING`)는 VideoToolbox 동작 때문이라 가져오지 않았습니다. NVENC는 목표보다 낮은 비트레이트를 쓰지만 화질 차이는 작습니다. 수치는 아래에 있습니다.
- HEVC 레벨을 지정하면 NVENC에 그대로 넘기고, H.264는 소프트웨어 인코더처럼 무시합니다.
- 드라이버의 `nvEncodeAPI64.dll`(NVENC API 12.1)만 씁니다. CUDA toolkit이나 SDK는 설치하지 않아도 됩니다.
- `register()`는 Windows에서 시작할 때 HEVC 확인용 NVENC 세션을 별도 스레드로 한 번 엽니다(약 0.5초). EC 내보내기는 그 결과를 쓰지 않습니다.
- Main 10과 품질 모드는 FilmCraft를 고치지 않아도 됩니다. `Nvenc::encode_10`이 있어 이 레포에서 10비트 4:2:0을 만들어 넘기면 Main 10이 되고, 품질 모드는 `Config`에 없어 FilmCraft 수정이 필요합니다.

### Windows에서 확인한 것

2026-11-08, Windows 11, NVIDIA GeForce RTX 5060(드라이버 617.42), rustc 1.99.1에서 확인했습니다.

- 빌드에는 rustc 1.95 이상이 필요합니다. 워크스페이스의 `rust-version`이 1.95입니다. 1.93이 깔린 머신은 `rustup update stable`로 올렸습니다.
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo build -p effectcraft -p effectcraft-cli`가 통과합니다.
- `cargo test -p effectcraft-export -p effectcraft-media -p effectcraft-host -p effectcraft-automation -p effectcraft-cli -p effectcraft`에서는 `automation_roots_confine_the_footage_a_project_names` 하나만 실패합니다. 업스트림 `v0.22.0`(`42e3c6a6`)도 Windows에서 같은 줄에서 실패하므로 이 포크와는 관계없습니다.
- `hardware_session_emits_every_frame_with_parameter_sets`는 H.264와 HEVC 모두 NVENC 세션을 실제로 열고 통과했습니다(RGBA 입력). NVENC가 없는 머신에서는 이 테스트가 인코딩 없이 통과합니다. 그래서 통과했다는 사실만으로는 하드웨어 경로를 확인한 것이 아닙니다.
- `effectcraft-cli --demo render --format h264|hevc --end 3`이 `NVENC hardware encoder` 로그를 남깁니다. 출력은 H.264 High, HEVC Main, 1920×1080, 29.97fps, 90프레임, BT.709 태그이고, ffmpeg로 끝까지 디코딩해도 오류가 없습니다.
- 같은 3초를 PNG로 렌더한 것과 비교했습니다(목표 10 Mbps).

  | 출력 | 비트레이트 | PSNR | 시간 |
  | - | - | - | - |
  | NVENC H.264 | 5.2 Mbps | 43.38 dB | 1.8초 |
  | 소프트웨어 H.264 | 9.1 Mbps | 43.60 dB | 2.4초 |
  | NVENC HEVC | 4.3 Mbps | 43.37 dB | 1.7초 |
  | 소프트웨어 HEVC | 10.0 Mbps | 43.59 dB | 53.5초 |

- Media Foundation은 H.264를 하드웨어로 디코딩합니다. NVENC 출력과 B-프레임이 있는 x264 출력 모두, 순차 재생과 앞뒤 탐색을 섞은 94프레임 전부 소프트웨어 디코더와 비트 단위로 같았습니다.
- HEVC는 HEVC Video Extensions가 없으면 `no HEVC decoder MFT (the HEVC Video Extensions are not installed)` 로그를 남기고 소프트웨어로 디코딩합니다. 확장을 설치한 상태로는 시험하지 않았습니다.
- 데스크톱 앱(`effectcraft --control 9877`)으로 mp4 가져오기, 프레임 렌더, H.264 내보내기, 종료까지 했습니다. 로그에 `Microsoft H264 Video Decoder MFT on NVIDIA GeForce RTX 5060`과 `NVENC hardware encoder`가 찍혔습니다.

## FilmCraft 수정이 필요한 때

`filmcraft-platform`의 공개 API로 표현되면 이 레포만 고칩니다. 새로운 VideoToolbox 호출이 필요하면 FilmCraft를 고칩니다. 이 워크스페이스는 `unsafe_code = "forbid"`이고, VideoToolbox FFI는 전부 `filmcraft-platform`에 있기 때문입니다.

| 바꾸려는 것 | FilmCraft 수정 | 근거 |
| - | - | - |
| 목표 비트레이트, 상한 배수(`RATE_CEILING`), 키프레임 간격 | 불필요 | `VtConfig` 필드입니다 |
| H.264 Baseline·Main·High, HEVC Main 선택 | 불필요 | `VtProfile`에 있습니다 |
| CBR, VBR 선택 | 불필요 | `VtRate`에 있습니다 |
| 하드웨어로 보낼 작업, 폴백 조건, 로그 | 불필요 | `crates/export/src/hardware_macos.rs`입니다 |
| 인코더 앞의 8비트 4:2:0 변환 | 불필요 | `crates/export/src/encode.rs`입니다 |
| 하드웨어 디코딩 켜기와 끄기, 통계 | 불필요 | `filmcraft_codecs::hw`에 있습니다 |
| 품질 모드, 무손실(`kVTCompressionPropertyKey_Quality`) | 필요 | `VtRate`에 CBR과 VBR만 있습니다 |
| `DataRateLimits` 완전 제거, `VariableBitRate`, VBV 속성 | 필요 | `VtRate::Vbr`이 상한을 항상 설정합니다 |
| 10비트, 4:2:2 인코딩 | 필요 | `VtProfile`이 8비트뿐이고 입력이 `NV12_VIDEO`로 고정입니다 |
| 알파 포함 HEVC, ProRes 하드웨어 인코딩 | 필요 | `VtCodec`에 `H264`와 `Hevc`만 있습니다 |
| VP9, AV1 등의 하드웨어 디코딩 | 필요 | 디코더가 `avcC`와 `hvcC` 스트림만 받습니다 |
| `filmcraft-platform` 내부의 버그 | 필요 | FFI가 그 크레이트에 있습니다 |

결과가 이상하다고 곧바로 FilmCraft 수정으로 가지 않습니다. 먼저 SDK 헤더(`$(xcrun --show-sdk-path)/System/Library/Frameworks/VideoToolbox.framework/Headers/`)와 대조합니다. `DataRateLimits` 상한 때문에 비트레이트가 깎인 문제는 FilmCraft를 고치지 않고 이 레포의 값 하나로 해결됐습니다.

## 수정이 필요할 때의 절차

1. 고정 커밋에 이미 있는지 확인합니다. 루트 `Cargo.toml`의 `filmcraft-*` rev를 쓰고, FilmCraft 클론에서 실행합니다: `git show <rev>:crates/platform/src/videotoolbox_encode.rs`
2. 가져올 수 있는 작업이 있는지 확인합니다: `gh pr list --repo storytold/filmcraft --state open --search videotoolbox`
3. 사용자에게 묻습니다. 포크 생성과 push는 외부에 보이는 동작입니다.
4. 포크를 만듭니다: `gh repo fork storytold/filmcraft --remote=false`
5. 포크를 `FilmCraft-Fork`에 클론하고 원본을 `upstream`으로 추가합니다.
6. 고정 커밋에서 브랜치를 땁니다: `git worktree add ../FilmCraft-VideoToolBox -b videotoolbox <rev>`. FilmCraft `main`에서 따지 않습니다. 2026-11-06 기준 `main`이 고정 커밋보다 1578커밋 앞서 있어 관련 없는 변경이 함께 들어옵니다.
7. 루트 `Cargo.toml`의 `[patch."https://github.com/storytold/filmcraft"]` 구역으로 연결합니다. 업스트림의 rev 줄은 그대로 둡니다. 루트가 쓰는 `filmcraft-*` 크레이트 전부를 포크의 같은 커밋으로 돌립니다. 일부만 돌리면 FilmCraft 타입이 두 벌이 되어 빌드가 깨질 것으로 봅니다. 이 연결 방식은 아직 시험하지 않았습니다.

## 릴리즈 반영과의 관계

- FilmCraft 포크가 없으면 추가 작업이 없습니다.
- FilmCraft 포크가 있으면 반영한 릴리즈의 `filmcraft-*` rev를 확인합니다. 바뀌었으면 새 rev를 FilmCraft 쪽 `videotoolbox`에 먼저 반영하고 `[patch]`의 rev를 갱신합니다.
- `v0.19.0`부터 `v0.21.1`까지 rev는 `09aaf9bf`로 같았습니다. `v0.25.1`은 `e7345f6e`입니다.

## 현재 상태

2026-11-29 기준 `M1nu0x0/filmcraft`는 없습니다. 이 브랜치는 수정하지 않은 `storytold/filmcraft`의 `e7345f6e`(`v0.25.1`)를 씁니다.
