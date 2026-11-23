# TunnelBar

메뉴 막대에서 `kubectl port-forward` 터널을 켜고 끄는 macOS 앱.

[English](README.md)

<img src="screenshots/menu.png" alt="메뉴" width="410">

`kubectl port-forward`마다 터미널 탭을 열어두고, 끊길 때마다 다시 띄우는 일은 번거롭다. TunnelBar는 터널을 메뉴 막대에서 클릭 한 번으로 켜고, 끊기면 다시 연결한다. 실행에 필요한 것은 `kubectl`뿐이다.

## 기능

- 터널별 켜기/끄기, dev와 prod 그룹 구분
- 메뉴 막대 아이콘으로 상태 표시: 꺼짐, dev 켜짐, prod 켜짐 (prod 우선)
- 끊기면 1, 2, 4, 8, 16초, 이후 30초 간격으로 자동 재연결
- 로컬 포트가 사용 중이면 실패 대신 대기
- 복사 버튼: 터널 URL, 없으면 `127.0.0.1:<로컬 포트>`
- `kubectl ... port-forward ...` 명령을 붙여넣어 터널 추가
- 로그인 시 실행
- 한국어·영어 UI (기본값은 시스템 언어)

## 요구 사항

- macOS 14 이상
- 빌드용 [Rust](https://rustup.rs) (edition 2024)
- `kubectl`과 사용할 context

## 설치

미리 빌드된 배포판은 없다. 소스에서 빌드해 설치한다.

```sh
git clone https://github.com/JisuNa/tunnelbar.git
cd tunnelbar
./bundle.sh
```

`bundle.sh`는 릴리스 빌드 후 `TunnelBar.app`으로 묶고 ad-hoc 서명한다. 실행 중인 TunnelBar를 종료하고 `/Applications/TunnelBar.app`을 교체한 뒤 실행한다.

## 설정

메뉴에서 **설정…** (`⌘,`)을 연다. **터널** 탭에서 터널을 추가하고 수정한다. **일반** 탭에서 UI 언어(시스템, 한국어, 영어)를 고르면 바로 적용된다.

<img src="screenshots/settings.png" alt="설정" width="640">

설정 파일 위치:

```
~/Library/Application Support/TunnelBar/tunnels.json
```

첫 실행 시 예시 터널이 들어간다. 자기 클러스터에 맞게 바꾼다.

```json
[
  {
    "name": "Grafana",
    "prod": false,
    "context": "my-dev-cluster",
    "namespace": "monitoring",
    "target": "svc/grafana",
    "local_port": 10000,
    "remote_port": 80,
    "url": "http://localhost:10000"
  }
]
```

| 필드 | 의미 |
|------|------|
| `name` | 메뉴에 표시할 이름 |
| `prod` | `true`면 prod 그룹 |
| `context` | kubeconfig context (`--context`) |
| `namespace` | 네임스페이스 (`-n`) |
| `target` | `svc/<이름>`, `pod/<이름>`, `deploy/<이름>` 등. 이름만 쓰면 `pod/<이름>` |
| `local_port` / `remote_port` | `<로컬>:<원격>` |
| `url` | 선택. 복사 버튼이 복사할 값 |

붙여넣기는 `--context`, `-n`/`--namespace`, 대상, `<로컬>:<원격>`을 읽고 나머지 옵션은 건너뛴다. `:<원격>` 형식(임의 로컬 포트)은 지원하지 않는다.

## 동작 방식

- 터널마다 `kubectl --context <ctx> -n <ns> port-forward <대상> <로컬>:<원격>`을 실행한다.
- macOS 앱은 `PATH`가 최소한이라, 로그인 셸의 `PATH`를 한 번 읽어(`$SHELL -lic 'echo $PATH'`) `kubectl`과 인증 플러그인을 찾는다.
- `kubectl`이 `Forwarding from`을 출력하면 연결됨으로 본다. 종료되면 마지막 에러 한 줄을 보여주고 백오프 후 재시도한다.

## 보안

TunnelBar는 사용자의 kubeconfig 권한으로 `kubectl`을 실행한다. prod 터널은 운영 클러스터에 실제로 연결된다. `kubectl port-forward`는 기본으로 `127.0.0.1`에서만 연다.

이슈를 올릴 때는 로그와 스크린샷에서 클러스터 이름, ARN 등 실제 context 값을 지운다.

## 문제 해결

| 메시지 | 해결 |
|--------|------|
| `kubectl 실행 실패` | 로그인 셸 `PATH`에 `kubectl`이 있는지 확인하고 TunnelBar를 다시 실행 |
| `포트 사용 중` | `lsof -i :<포트>`로 프로세스 확인, 또는 다른 로컬 포트 사용 |
| `tunnels.json 형식 오류` | 깨진 파일은 `tunnels.json.bad`로 옮겨진다. 고친 뒤 원래 이름으로 되돌린다 |

## 삭제

1. 메뉴에서 **로그인 시 실행**을 끄고 종료한다.
2. `/Applications/TunnelBar.app`을 지운다.
3. `~/Library/Application Support/TunnelBar/`를 지운다.

## 개발

```sh
cargo run       # 번들 없이 실행
cargo test      # 파서, 검증, 설정, 백오프, 프로세스 감시
```

`assets/app-icon.svg`를 고친 뒤 앱 아이콘 다시 만들기:

```sh
swift assets/svg2png.swift assets/app-icon.svg icon.png 1024
```

그다음 `iconutil`로 `icon.png`에서 `AppIcon.icns`를 만든다.

## 라이선스

[MIT](LICENSE)
